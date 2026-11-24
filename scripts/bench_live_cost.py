#!/usr/bin/env python3
"""Test simple cost models against archived live delivery and byte handoffs."""

import argparse
from collections import defaultdict
import gzip
from itertools import product
import json
from pathlib import Path
from statistics import median

ANCHORS = ((1, 1), (4, 1), (1, 4))
RATES = (1_000, 10_000)


def workload_path(workload):
    if not (
        workload["fixture"] == "small-json"
        and workload["durability"] == "fast"
        and workload["pools"]["bytes"] == 64 * 1024 * 1024
        and workload["readers"]["consumption"] == "full"
        and not workload["readers"].get("tags")
    ):
        return None

    writer, reader = workload["writers"], workload["readers"]
    if writer["language"] != reader["language"]:
        return None
    transports = writer["transport"], reader["transport"]
    if writer["language"] == "rust" and transports == ("local", "local") and workload["seconds"] == 1:
        return "rust/local-local"
    if workload["seconds"] == 2:
        if transports == ("local", "local") and writer["language"] in {"c", "cli", "go", "node", "python", "rust"}:
            return f'{writer["language"]}/local-local'
        if writer["language"] == "cli" and transports in (
            ("https", "https"), ("udp", "local"), ("udp", "udp")
        ):
            return f"cli/{transports[0]}-{transports[1]}"
    return None


def rows_from(path):
    opener = gzip.open if path.suffix == ".gz" else open
    with opener(path, "rt", encoding="utf-8") as source:
        metadata = json.loads(next(source))
        workload = metadata["workload"]
        route = workload_path(workload)
        if route is None:
            raise ValueError(f"{path} does not contain a calibrated fan-in workload")
        for line in source:
            trial = json.loads(line)
            if trial["layout"] != "single" or trial.get("status", "measured") != "measured":
                continue
            name = trial["build"]
            build = metadata["builds"][name]
            key = (metadata["host"], name, build["revision"], route, workload["seconds"])
            topology = trial["writers"], trial["readers_per_pool"]
            yield key, (trial["offered_per_second"], topology), trial["pools"]["active-0"]


def kept_up(stats):
    return (stats["all_readers_verified"] == stats["scheduled"]
            and not any(stats[field] for field in (
                "queue_rejected", "reader_errors", "duplicates", "reordered",
            )))


def fit(rows, rate, seconds):
    anchors = [rows.get((rate, topology), []) for topology in ANCHORS]
    # Verified delivery can still lag far behind the offered rate after the
    # drain. Avoid fitting a small-load model to these anchors.
    if not all(samples and all(
        kept_up(stats) and stats["fully_verified_per_second"] >= 0.9 * rate
        for stats in samples
    ) for samples in anchors):
        return None
    baseline, writer, reader = (
        median(stats["scheduled_to_last_reader_p95_ns"] for stats in samples)
        for samples in anchors
    )
    return {
        "seconds": seconds,
        "baseline_p95_ns": baseline,
        "extra_writer_p95_ns": (writer - baseline) / 3,
        "extra_reader_p95_ns": (reader - baseline) / 3,
    }


def predict(fits, rate, writers, readers):
    if rate not in fits or not (1 <= writers <= 4 and 1 <= readers <= 4):
        return {"status": "outside-calibrated-load"}
    coeff = fits[rate]
    delay_ns = (
        coeff["baseline_p95_ns"]
        + coeff["extra_writer_p95_ns"] * (writers - 1)
        + coeff["extra_reader_p95_ns"] * (readers - 1)
    )
    if delay_ns <= 0:
        return {"status": "additive-model-failed"}
    # Approximate the post-schedule drain with the predicted p95.
    return {
        "status": "estimated",
        "p95_ms": delay_ns / 1e6,
        "verified_per_second": rate / (1 + delay_ns / (coeff["seconds"] * 1e9)),
    }


def check(rows, fits):
    validation = []
    for (rate, topology), samples in sorted(rows.items()):
        if topology != (4, 4):
            continue
        p95_ns = [row["scheduled_to_last_reader_p95_ns"] for row in samples]
        prediction = predict(fits, rate, *topology)
        p95_ns = [value for value in p95_ns if value is not None]
        measured_p95 = median(p95_ns) / 1e6 if p95_ns else None
        measured_rate = median(row["fully_verified_per_second"] for row in samples)
        comparison = {"offered_per_second": rate, "writers": 4, "readers": 4,
                      "prediction": prediction, "trials": len(samples),
                      "all_trials_kept_up": all(map(kept_up, samples)),
                      "measured_p95_ms": measured_p95, "measured_verified_per_second": measured_rate}
        if len(p95_ns) > 1:
            comparison["measured_p95_ms_range"] = [min(p95_ns) / 1e6, max(p95_ns) / 1e6]
        if prediction["status"] == "estimated":
            if len(p95_ns) > 1:
                comparison["latency_in_measured_range"] = (
                    min(p95_ns) / 1e6 <= prediction["p95_ms"] <= max(p95_ns) / 1e6
                )
            if measured_p95:
                comparison["latency_estimate_over_measured"] = prediction["p95_ms"] / measured_p95
            comparison["throughput_error_pct_of_offered"] = (
                100 * (prediction["verified_per_second"] - measured_rate) / rate
            )
        validation.append(comparison)
    return validation


def byte_handoff(path):
    with path.open(encoding="utf-8") as source:
        header = json.loads(next(source))
        costs = defaultdict(list)
        for line in source:
            row = json.loads(line)
            costs[row["engine"], row["lane"], row["job"]].append(
                row["elapsed_ns"] / row["verified"]
            )

    result = []
    small_bytes, medium_bytes, image_bytes = 64, 16_384, 196_992
    for engine, lane, job in sorted(costs):
        if job != "png":
            continue
        # Python names the 64-byte explicit Lite3 lane separately from typed bytes.
        small_job = "lite364" if engine == "python" else "bytes64"
        small = median(costs[engine, lane, small_job])
        medium = median(costs[engine, lane, "lite3"])
        images = costs[engine, lane, job]
        measured = median(images)
        slope = (medium - small) / (medium_bytes - small_bytes)
        fixed = small - small_bytes * slope
        predicted = fixed + slope * image_bytes
        result.append({
            "file": str(path), "host": header["host"], "engine": engine, "lane": lane,
            "fit_payload_bytes": [small_bytes, medium_bytes], "fixed_ns": fixed,
            "ns_per_payload_byte": slope, "held_out_payload_bytes": image_bytes,
            "estimated_ns": predicted, "measured_ns": measured,
            "measured_ns_range": [min(images), max(images)],
            "error_pct": 100 * (predicted / measured - 1),
        })
    if not result:
        raise ValueError(f"{path} contains no held-out PNG handoff")
    return result


def tag_scan(path):
    with path.open(encoding="utf-8") as source:
        header = json.loads(next(source))
        cases = {(row["payload"], row["every"]): row for row in map(json.loads, source)}
    results = []
    for payload in sorted({kind for kind, _ in cases}):
        sparse, anchor, held_out = (cases[payload, every] for every in (1000, 100, 10))
        for build in sorted(header["builds"]):
            sparse_time = median(sparse["evidence"][build]["elapsed_ns"])
            anchor_time = median(anchor["evidence"][build]["elapsed_ns"])
            holdout_samples = held_out["evidence"][build]["elapsed_ns"]
            ns_per_match = (anchor_time - sparse_time) / (anchor["matches"] - sparse["matches"])
            scan_time = sparse_time - ns_per_match * sparse["matches"]
            predicted = scan_time + ns_per_match * held_out["matches"]
            actual = median(holdout_samples)
            results.append({
                "payload": payload, "build": build, "examined": header["records"],
                "ns_per_record": scan_time / header["records"], "extra_ns_per_match": ns_per_match,
                "held_out_matches": held_out["matches"], "estimated_ns": predicted,
                "measured_ns": actual, "measured_ns_range": [min(holdout_samples), max(holdout_samples)],
                "error_pct": 100 * (predicted / actual - 1),
            })
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("evidence", nargs="+", type=Path, help="archived JSONL result files")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--workload", type=Path, help="predict one supported live workload")
    mode.add_argument("--byte-handoff", action="store_true",
                      help="fit 64 B and 16 KiB Lite3 handoffs and check the held-out image")
    mode.add_argument("--tag-scan", action="store_true",
                      help="fit sparse CLI tag scans and check the held-out 10% match rate")
    args = parser.parse_args()
    if args.byte_handoff:
        print(json.dumps([fit for file in args.evidence for fit in byte_handoff(file)], indent=2))
        return
    if args.tag_scan:
        print(json.dumps([fit for file in args.evidence for fit in tag_scan(file)], indent=2))
        return
    workload = json.loads(args.workload.read_text(encoding="utf-8")) if args.workload else None
    route = workload_path(workload) if workload else None
    if workload and route is None:
        parser.error("calibration requires one-second local Rust or two-second fan-in, "
                     "with small JSON, full readers, fast durability and a 64 MiB pool")
    evidence = defaultdict(lambda: defaultdict(list))
    for path in args.evidence:
        for group, key, stats in rows_from(path):
            evidence[group][key].append(stats)

    output = []
    for (host, build, revision, measured_route, seconds), samples in sorted(evidence.items()):
        if route and route != measured_route:
            continue
        fits = {rate: coeff for rate in RATES if (coeff := fit(samples, rate, seconds)) is not None}
        report = {"host": host, "build": build, "revision": revision,
                  "path": measured_route, "fits": fits}
        if workload:
            report["workload"] = [
                {"offered_per_second": rate, "writers": w, "readers": r,
                 **predict(fits, rate, w, r)}
                for rate, w, r in product(workload["rates"], workload["writers"]["counts"],
                                          workload["readers"]["counts"])
            ]
        else:
            report["held_out"] = check(samples, fits)
        output.append(report)
    print(json.dumps(output, indent=2))


if __name__ == "__main__":
    main()
