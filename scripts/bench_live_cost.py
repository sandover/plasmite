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


def supported(workload):
    return (
        workload["fixture"] == "small-json"
        and workload["durability"] == "fast"
        and workload["seconds"] == 1
        and workload["pools"]["bytes"] == 64 * 1024 * 1024
        and workload["readers"]["consumption"] == "full"
        and not workload["readers"].get("tags")
        and all(
            workload[role]["language"] == "rust" and workload[role]["transport"] == "local"
            for role in ("writers", "readers")
        )
    )


def rows_from(path):
    opener = gzip.open if path.suffix == ".gz" else open
    with opener(path, "rt", encoding="utf-8") as source:
        metadata = json.loads(next(source))
        if not supported(metadata["workload"]):
            raise ValueError(f"{path} does not contain the matched local Rust sweep")
        for line in source:
            trial = json.loads(line)
            if trial["layout"] != "single" or trial.get("status", "measured") != "measured":
                continue
            name = trial["build"]
            build = metadata["builds"][name]
            key = (metadata["host"], name, build["revision"])
            topology = trial["writers"], trial["readers_per_pool"]
            yield key, (trial["offered_per_second"], topology), trial["pools"]["active-0"]


def kept_up(stats):
    return (stats["all_readers_verified"] == stats["scheduled"]
            and not any(stats[field] for field in (
                "queue_rejected", "reader_errors", "duplicates", "reordered",
            )))


def fit(rows, rate):
    anchors = [rows.get((rate, topology), []) for topology in ANCHORS]
    if not all(samples and all(map(kept_up, samples)) for samples in anchors):
        return None
    baseline, writer, reader = (
        median(stats["scheduled_to_last_reader_p95_ns"] for stats in samples)
        for samples in anchors
    )
    return {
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
        "verified_per_second": rate / (1 + delay_ns / 1e9),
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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("evidence", nargs="+", type=Path, help="archived JSONL result files")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--workload", type=Path, help="predict one supported live workload")
    mode.add_argument("--byte-handoff", action="store_true",
                      help="fit 64 B and 16 KiB Lite3 handoffs and check the held-out image")
    args = parser.parse_args()
    if args.byte_handoff:
        print(json.dumps([fit for file in args.evidence for fit in byte_handoff(file)], indent=2))
        return
    workload = json.loads(args.workload.read_text(encoding="utf-8")) if args.workload else None
    if workload and not supported(workload):
        parser.error("calibration requires local Rust, small JSON, full readers, fast durability, "
                     "and a one-second schedule against a 64 MiB pool")
    evidence = defaultdict(lambda: defaultdict(list))
    for path in args.evidence:
        for group, key, stats in rows_from(path):
            evidence[group][key].append(stats)

    output = []
    for (host, build, revision), samples in sorted(evidence.items()):
        fits = {rate: coeff for rate in RATES if (coeff := fit(samples, rate)) is not None}
        report = {"host": host, "build": build, "revision": revision, "fits": fits}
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
