# Release scorecard for 1.3.0 and 2.0.1

Three matched rounds compare Plasmite 1.3.0 (`04db8c01`) with the 2.0.1 candidate (`a43117e6`) from [build-only run 46991898510](https://github.com/sandover/plasmite/actions/runs/46991898510). The Mac runs on physical hardware. The Debian and Windows guests run under VMware Fusion on that Mac. The tables show the median, range, and number of rounds. For capacity, we check one full pool per build and size. Lower is better for time, waiting CPU, and dropped messages.

The candidate uses the SDK, Python wheel and npm package from the same build run. The 1.3.0 ARM64 Python guests and Debian Node use builds from their release tag.

The Mac and its guests took turns. Build and test work finished before measurements began. The Windows VM remained on during the Mac run, with routine background desktop activity.

The package-runner rows use three rounds of fresh and cached launches of the published 2.0.1 packages from [release build 47014187541](https://github.com/sandover/plasmite/actions/runs/47014187541). The catalog stores these trials separately.

In the local latency test, one CLI sends five messages per second. The clock starts at feed and stops after a waiting reader checks the payload. The Wi-Fi delivery clock starts on the sending Mac and includes an acknowledgement from the checking Mac. Bare TCP echo runs at the same ten messages per second as LAN delivery, once per round.

[Workloads and commands](scorecard.md) · [Evidence catalog](catalog.json) · [Restore instructions](benchmarking.md)

## Mac

Physical Mac, Apple M5 Pro (Mac17,9), macOS 27.2.1, 48 GiB, APFS.

The LAN peer was a physical Apple M3 MacBook Air (Mac15,12) on macOS 27.2.1. Both Macs used Wi-Fi.

| Measure | baseline | candidate | network | Candidate change |
| --- | --- | --- | --- | --- |
| Rust peak sustained feed and follow (messages/s) | 90,864 [90,738–94,053], n=3 | 692,137 [686,813–730,188], n=3 | — | 7.6× faster |
| CLI peak sustained pipe feed and follow (messages/s) | 65,427 [64,912–66,197], n=3 | 915,229 [877,354–924,591], n=3 | — | 14× faster |
| Waiting reader p50 (ms) | 31.31 [20.32–33.45], n=3 | 0.45 [0.45–0.49], n=3 | — | 69× faster |
| Waiting reader p95 (ms) | 56.45 [55.27–57.61], n=3 | 0.56 [0.56–0.58], n=3 | — | 101× faster |
| CLI feed process p50 (ms) | 3.97 [3.96–3.97], n=3 | 3.09 [3.04–3.12], n=3 | — | 22% less time |
| uvx cold start p50 (ms) | 1,690 [1,154–1,822], n=3 | 1,393 [1,384–1,487], n=3 | — | 18% less time |
| npx cold start p50 (ms) | 2,576 [2,157–2,840], n=3 | 3,603 [3,541–3,665], n=3 | — | 40% longer |
| MCP stdio feed call p50 (ms) | 0.05404 [0.05367–0.05533], n=3 | 0.06235 [0.05123–0.06431], n=3 | — | 15% longer |
| MCP HTTPS feed call p50 (ms) | 0.24 [0.23–0.26], n=3 | 0.24 [0.23–0.27], n=3 | — | 0.1% longer |
| LAN TCP echo p50 (ms) | — | — | 9.71 [8.99–11.34], n=3 | — |
| LAN TCP echo p95 (ms) | — | — | 135.5 [134.29–139.68], n=3 | — |
| LAN HTTPS delivery round trip p50 (ms) | 46.69 [46.22–49.66], n=3 | 12.03 [11.29–12.82], n=3 | — | 3.9× faster |
| LAN HTTPS delivery round trip p95 (ms) | 156.71 [145.53–197.85], n=3 | 121.76 [119.58–123.64], n=3 | — | 22% less time |
| LAN UDP delivery round trip p95 (ms) | 165.5 [158.91–176.06], n=3 | 126.83 [111.36–131.52], n=3 | — | 23% less time |
| LAN HTTPS catch-up p50 (ms) | 250.62 [175.31–303.64], n=3 | 248.59 [92.52–293.52], n=3 | — | 0.8% less time |
| Quiet CLI reader, 16 waiting (% of one core per reader) | 0.04968 [0.04391–0.05071], n=3 | 0.0035 [0.00348–0.0035], n=3 | — | 93% less CPU |
| small JSON in a 1 MiB pool (messages retained) | 1,826 [1,826–1,826], n=1 | 3,173 [3,173–3,173], n=1 | — | 1.74× as many |
| agent handoff in a 1 MiB pool (messages retained) | 1,223 [1,223–1,223], n=1 | 1,763 [1,763–1,763], n=1 | — | 1.44× as many |
| Physical ARM board ingest, delivery and idle (board) | Physical board measurements are tracked separately | Physical board measurements are tracked separately | — | — |

| Measure | baseline | candidate | Candidate change |
| --- | --- | --- | --- |
| Rust one message at a time (messages/s) | 90,864 [90,738–94,053], n=3 | 182,063 [182,059–185,378], n=3 | 2× faster |
| Rust feed and follow in batches of 64 (messages/s) | 1.x has no Rust batch API | 692,137 [686,813–730,188], n=3 | — |
| Retained CI logs, local (s) | 0.31 [0.31–0.31], n=3 | 0.34 [0.34–0.34], n=3 | 9.8% longer |
| Retained CI logs, HTTPS (s) | 0.56 [0.55–0.57], n=3 | 0.38 [0.37–0.38], n=3 | 32% less time |
| 192 KiB PNG in a 64 MiB pool (messages retained) | 334 [334–334], n=1 | 251 [251–251], n=1 | 25% fewer |
| RUST 16 KiB text replay (messages/s) | 129,146 [126,572–131,382], n=3 | 137,665 [136,161–138,735], n=3 | 6.6% faster |
| PYTHON small JSON handoff (messages/s) | 47,829 [47,820–48,092], n=3 | 159,346 [157,266–159,378], n=3 | 3.3× faster |
| PYTHON small JSON feed call (calls/s) | 61,682 [61,640–61,866], n=3 | 276,129 [272,336–277,507], n=3 | 4.5× faster |
| PYTHON small JSON read call (calls/s) | 224,718 [224,033–227,447], n=3 | 599,202 [598,924–603,511], n=3 | 2.7× faster |
| NODE small JSON replay (messages/s) | 212,632 [212,128–215,734], n=3 | 335,309 [327,397–337,542], n=3 | 58% faster |
| NODE small JSON feed call (calls/s) | 62,615 [60,592–62,920], n=3 | 166,907 [162,480–167,229], n=3 | 2.7× faster |
| NODE small JSON read call (calls/s) | 227,172 [226,883–229,086], n=3 | 332,548 [324,240–332,791], n=3 | 46% faster |
| GO small JSON replay (messages/s) | 382,630 [380,926–388,514], n=3 | 524,847 [511,389–526,433], n=3 | 37% faster |
| uvx warm start p50 (ms) | 65.13 [64.08–65.15], n=3 | 61.63 [61.63–62.73], n=3 | 5.4% less time |
| npx warm start p50 (ms) | 458.66 [410.15–477.94], n=3 | 465.11 [450.57–493.04], n=3 | 1.4% longer |
| Quiet CLI reader, 1 waiting (% of one core per reader) | 0.07175 [0.07085–0.07773], n=3 | 0.00459 [0.00448–0.00567], n=3 | 94% less CPU |
| Quiet PYTHON reader, 1 waiting (% of one core per reader) | 0.07523 [0.07433–0.07772], n=3 | 0.00616 [0.00534–0.00672], n=3 | 92% less CPU |
| Quiet PYTHON reader, 16 waiting (% of one core per reader) | 0.04915 [0.04808–0.0508], n=3 | 0.00329 [0.00284–0.00343], n=3 | 93% less CPU |
| Quiet NODE reader, 1 waiting (% of one core per reader) | 0.07697 [0.07529–0.07835], n=3 | 0.00615 [0.00587–0.00615], n=3 | 92% less CPU |
| Quiet NODE reader, 16 waiting (% of one core per reader) | 0.04871 [0.04765–0.04998], n=3 | 0.00339 [0.00331–0.00372], n=3 | 93% less CPU |
| LAN HTTPS delivery round trip: missing (messages) | 0 [0–0], n=3 | 0 [0–0], n=3 | Same |
| LAN HTTPS delivery round trip: duplicates (messages) | 0 [0–0], n=3 | 0 [0–0], n=3 | Same |
| LAN HTTPS delivery round trip: reordered (messages) | 0 [0–0], n=3 | 0 [0–0], n=3 | Same |
| LAN UDP delivery round trip p50 (ms) | 42.24 [40.71–51.05], n=3 | 10.11 [9.84–11.29], n=3 | 4.2× faster |
| LAN UDP delivery round trip: missing (messages) | 0 [0–0], n=3 | 0 [0–0], n=3 | Same |
| LAN UDP delivery round trip: duplicates (messages) | 0 [0–0], n=3 | 0 [0–0], n=3 | Same |
| LAN UDP delivery round trip: reordered (messages) | 0 [0–0], n=3 | 0 [0–0], n=3 | Same |

### Tagged messages

| Measure | baseline | candidate | Candidate change |
| --- | --- | --- | --- |
| CLI one tag replay (messages/s) | 364,499 [361,756–365,256], n=3 | 858,854 [856,164–860,380], n=3 | 2.4× faster |
| CLI one tag handoff (messages/s) | 654.92 [635.55–661.52], n=3 | 30,310 [29,197–36,253], n=3 | 46× faster |
| CLI two tags replay (messages/s) | 352,278 [341,650–385,732], n=3 | 825,455 [798,117–841,896], n=3 | 2.3× faster |
| CLI two tags handoff (messages/s) | 662.68 [660.93–663.96], n=3 | 29,808 [29,371–37,421], n=3 | 45× faster |
| RUST one tag replay (messages/s) | 845,111 [840,307–855,870], n=3 | 991,449 [989,318–992,104], n=3 | 17% faster |
| RUST one tag handoff (messages/s) | 80,839 [79,520–82,234], n=3 | 214,180 [212,971–217,431], n=3 | 2.6× faster |
| RUST two tags replay (messages/s) | 800,398 [796,813–817,482], n=3 | 943,031 [941,163–950,062], n=3 | 18% faster |
| RUST two tags handoff (messages/s) | 81,821 [81,232–82,473], n=3 | 206,801 [205,640–210,128], n=3 | 2.5× faster |
| PYTHON one tag replay (messages/s) | 219,729 [219,609–219,882], n=3 | 530,047 [525,045–533,597], n=3 | 2.4× faster |
| PYTHON one tag handoff (messages/s) | 46,656 [46,262–46,713], n=3 | 152,831 [152,219–153,452], n=3 | 3.3× faster |
| PYTHON two tags replay (messages/s) | 212,418 [211,924–213,241], n=3 | 504,993 [504,057–519,063], n=3 | 2.4× faster |
| PYTHON two tags handoff (messages/s) | 46,069 [45,876–46,230], n=3 | 150,128 [147,628–150,805], n=3 | 3.3× faster |
| NODE one tag replay (messages/s) | 196,732 [195,986–199,721], n=3 | 227,947 [227,817–228,681], n=3 | 16% faster |
| NODE one tag handoff (messages/s) | 46,120 [45,868–46,341], n=3 | 84,012 [83,033–85,000], n=3 | 82% faster |
| NODE two tags replay (messages/s) | 186,901 [185,570–187,021], n=3 | 210,997 [199,898–215,306], n=3 | 13% faster |
| NODE two tags handoff (messages/s) | 44,238 [44,016–44,463], n=3 | 77,845 [77,491–78,186], n=3 | 76% faster |
| ASYNC-PYTHON one tag replay (messages/s) | 217,452 [217,407–217,957], n=3 | 437,692 [435,352–449,090], n=3 | 2× faster |
| ASYNC-PYTHON one tag handoff (messages/s) | 45,959 [45,463–46,549], n=3 | 65,852 [64,295–67,286], n=3 | 43% faster |
| ASYNC-PYTHON two tags replay (messages/s) | 213,818 [210,769–214,619], n=3 | 428,672 [425,620–433,371], n=3 | 2× faster |
| ASYNC-PYTHON two tags handoff (messages/s) | 45,361 [41,658–45,569], n=3 | 64,078 [61,895–66,691], n=3 | 41% faster |
| C one tag replay (messages/s) | 648,779 [631,029–714,942], n=3 | 1,086,788 [1,083,424–1,098,987], n=3 | 68% faster |
| C one tag handoff (messages/s) | 76,850 [70,630–77,710], n=3 | 249,920 [249,581–250,027], n=3 | 3.3× faster |
| C two tags replay (messages/s) | 675,154 [603,891–678,097], n=3 | 1,031,992 [1,028,051–1,039,655], n=3 | 53% faster |
| C two tags handoff (messages/s) | 76,047 [76,022–76,275], n=3 | 241,563 [239,390–242,702], n=3 | 3.2× faster |
| GO one tag replay (messages/s) | 390,431 [382,337–392,779], n=3 | 482,801 [482,406–483,652], n=3 | 24% faster |
| GO one tag handoff (messages/s) | 61,669 [61,573–62,014], n=3 | 149,971 [149,921–150,748], n=3 | 2.4× faster |
| GO two tags replay (messages/s) | 353,828 [337,919–364,218], n=3 | 460,616 [454,497–461,561], n=3 | 30% faster |
| GO two tags handoff (messages/s) | 60,046 [60,043–60,178], n=3 | 147,580 [146,728–148,661], n=3 | 2.5× faster |
| CLI tag-filtered delivery p50 (ms) | 41.16 [33.72–45.94], n=3 | 0.57 [0.51–0.6], n=3 | 72× faster |
| CLI tag-filtered delivery p95 (ms) | 53.03 [43.06–57.08], n=3 | 0.71 [0.6–0.73], n=3 | 75× faster |
| CLI tag-filtered wait CPU (% of one core per reader) | 0.15 [0.15–0.16], n=3 | 0.02943 [0.02904–0.032], n=3 | 81% less CPU |
| PYTHON tag-filtered delivery p50 (ms) | 35.9 [28.62–36.38], n=3 | 0.71 [0.67–0.98], n=3 | 51× faster |
| PYTHON tag-filtered delivery p95 (ms) | 45.94 [42.25–58.64], n=3 | 0.96 [0.78–1.17], n=3 | 48× faster |
| PYTHON tag-filtered wait CPU (% of one core per reader) | 0.2 [0.2–0.21], n=3 | 0.04958 [0.04862–0.05798], n=3 | 75% less CPU |
| NODE tag-filtered delivery p50 (ms) | 27.41 [8.31–37.48], n=3 | 1.04 [0.96–1.12], n=3 | 26× faster |
| NODE tag-filtered delivery p95 (ms) | 55.43 [37.12–56.8], n=3 | 1.3 [1.06–1.47], n=3 | 43× faster |
| NODE tag-filtered wait CPU (% of one core per reader) | 0.38 [0.36–0.39], n=3 | 0.07879 [0.07722–0.09284], n=3 | 79% less CPU |
| CLI fetch last 20 matches (ms) | 5.7 [5.24–6.11], n=3 | 4.07 [3.94–4.33], n=3 | 28% less time |

### Large text

| Measure | baseline | candidate | Candidate change |
| --- | --- | --- | --- |
| CLI 256 KiB text replay (messages/s) | 1,985 [1,878–2,005], n=3 | 2,072 [2,061–2,168], n=3 | 4.4% faster |
| CLI 256 KiB text handoff (messages/s) | 199.61 [199.58–200.81], n=3 | 697.69 [693.09–700.97], n=3 | 3.5× faster |
| RUST 256 KiB text replay (messages/s) | 5,581 [5,359–5,625], n=3 | 9,742 [9,716–9,754], n=3 | 75% faster |
| RUST 256 KiB text handoff (messages/s) | 2,609 [2,575–2,611], n=3 | 2,247 [2,241–2,269], n=3 | 14% slower |
| PYTHON 256 KiB text replay (messages/s) | 1,796 [1,736–1,872], n=3 | 6,358 [6,328–6,365], n=3 | 3.5× faster |
| PYTHON 256 KiB text handoff (messages/s) | 579.92 [577.62–586.11], n=3 | 2,335 [2,322–2,348], n=3 | 4× faster |
| NODE 256 KiB text replay (messages/s) | 1,675 [1,667–1,691], n=3 | 3,909 [3,793–3,911], n=3 | 2.3× faster |
| NODE 256 KiB text handoff (messages/s) | 667.21 [660.13–670.89], n=3 | 1,361 [1,317–1,376], n=3 | 2× faster |
| ASYNC-PYTHON 256 KiB text replay (messages/s) | 1,798 [1,753–1,840], n=3 | 4,705 [4,686–4,785], n=3 | 2.6× faster |
| ASYNC-PYTHON 256 KiB text handoff (messages/s) | 594.69 [570.19–595.29], n=3 | 1,795 [1,795–1,865], n=3 | 3× faster |
| C 256 KiB text replay (messages/s) | 3,097 [3,076–3,100], n=3 | 6,336 [6,106–6,375], n=3 | 2× faster |
| C 256 KiB text handoff (messages/s) | 1,267 [1,264–1,270], n=3 | 2,635 [2,628–2,647], n=3 | 2.1× faster |
| GO 256 KiB text replay (messages/s) | 1,832 [1,816–1,868], n=3 | 1,660 [1,528–1,718], n=3 | 9.4% slower |
| GO 256 KiB text handoff (messages/s) | 594.05 [568.53–608.1], n=3 | 1,182 [1,164–1,216], n=3 | 99% faster |
| CLI 256 KiB text delivery p50 (ms) | 31.23 [28.82–37.84], n=3 | 5.02 [4.74–5.12], n=3 | 6.2× faster |
| CLI 256 KiB text delivery p95 (ms) | 60.27 [56.78–61.21], n=3 | 6.06 [5.46–6.12], n=3 | 9.9× faster |
| CLI 256 KiB text wait CPU (% of one core per reader) | 0.58 [0.56–0.61], n=3 | 0.22 [0.22–0.22], n=3 | 62% less CPU |
| 256 KiB text in an 8 MiB pool (messages retained) | 29 [29–29], n=1 | 30 [30–30], n=1 | 1.03× as many |

Restore `release-scorecard-2.0.1/mac` for the complete tables and checked samples.

## Debian ARM64 VM

Debian 13 ARM64 VMware Fusion VM, kernel 6.12.118+deb13-arm64, 4 vCPUs, 8 GiB, ext4, uncapped by the harness.

| Measure | baseline | candidate | Candidate change |
| --- | --- | --- | --- |
| Rust peak sustained feed and follow (messages/s) | 114,733 [114,716–114,807], n=3 | 859,979 [853,438–865,982], n=3 | 7.5× faster |
| CLI peak sustained pipe feed and follow (messages/s) | 84,605 [84,079–85,608], n=3 | 564,008 [511,141–605,245], n=3 | 6.7× faster |
| Waiting reader p50 (ms) | 3.97 [3.3–4.01], n=3 | 0.55 [0.54–0.63], n=3 | 7.2× faster |
| Waiting reader p95 (ms) | 5.88 [5.4–6.13], n=3 | 0.72 [0.68–0.76], n=3 | 8.2× faster |
| CLI feed process p50 (ms) | 0.39 [0.39–0.41], n=3 | 0.39 [0.38–0.39], n=3 | 0.8% less time |
| uvx cold start p50 (ms) | 1.3.0 PyPI has no Linux ARM64 wheel | 1,249 [1,145–1,414], n=3 | — |
| npx cold start p50 (ms) | 1.3.0 npm has no Linux ARM64 CLI | 3,085 [2,490–3,153], n=3 | — |
| MCP stdio feed call p50 (ms) | 0.05713 [0.05667–0.05804], n=3 | 0.07927 [0.07721–0.08027], n=3 | 39% longer |
| MCP HTTPS feed call p50 (ms) | 0.26 [0.22–0.27], n=3 | 0.21 [0.2–0.21], n=3 | 20% less time |
| Quiet CLI reader, 16 waiting (% of one core per reader) | 0.15 [0.14–0.16], n=3 | 0 [0–0], n=3 | Candidate median zero |
| small JSON in a 1 MiB pool (messages retained) | 1,826 [1,826–1,826], n=1 | 3,173 [3,173–3,173], n=1 | 1.74× as many |
| agent handoff in a 1 MiB pool (messages retained) | 1,223 [1,223–1,223], n=1 | 1,763 [1,763–1,763], n=1 | 1.44× as many |
| Physical ARM board ingest, delivery and idle (board) | Physical board measurements are tracked separately | Physical board measurements are tracked separately | — |

| Measure | baseline | candidate | Candidate change |
| --- | --- | --- | --- |
| Rust one message at a time (messages/s) | 114,733 [114,716–114,807], n=3 | 211,984 [211,984–213,126], n=3 | 85% faster |
| Rust feed and follow in batches of 64 (messages/s) | 1.x has no Rust batch API | 859,979 [853,438–865,982], n=3 | — |
| Retained CI logs, local (s) | 0.28 [0.28–0.3], n=3 | 0.32 [0.31–0.32], n=3 | 11% longer |
| Retained CI logs, HTTPS (s) | 0.43 [0.35–0.52], n=3 | 0.37 [0.37–0.38], n=3 | 14% less time |
| 192 KiB PNG in a 64 MiB pool (messages retained) | 334 [334–334], n=1 | 251 [251–251], n=1 | 25% fewer |
| RUST 16 KiB text replay (messages/s) | 167,433 [165,776–172,323], n=3 | 150,107 [147,134–150,267], n=3 | 10% slower |
| PYTHON small JSON handoff (messages/s) | 56,824 [56,284–57,379], n=3 | 201,826 [199,293–202,185], n=3 | 3.6× faster |
| PYTHON small JSON feed call (calls/s) | 77,559 [76,885–78,866], n=3 | 379,948 [378,853–385,214], n=3 | 4.9× faster |
| PYTHON small JSON read call (calls/s) | 223,059 [221,985–224,918], n=3 | 691,348 [682,865–702,791], n=3 | 3.1× faster |
| NODE small JSON replay (messages/s) | 222,224 [212,959–223,715], n=3 | 314,098 [305,364–315,946], n=3 | 41% faster |
| NODE small JSON feed call (calls/s) | 86,244 [84,366–87,432], n=3 | 187,651 [184,925–188,995], n=3 | 2.2× faster |
| NODE small JSON read call (calls/s) | 240,618 [231,254–243,480], n=3 | 344,370 [335,750–345,905], n=3 | 43% faster |
| GO small JSON replay (messages/s) | 505,017 [501,922–524,453], n=3 | 541,938 [539,251–543,445], n=3 | 7.3% faster |
| uvx warm start p50 (ms) | 1.3.0 PyPI has no Linux ARM64 wheel | 27.26 [26.24–28.41], n=3 | — |
| npx warm start p50 (ms) | 1.3.0 npm has no Linux ARM64 CLI | 353 [310.88–355.89], n=3 | — |
| Quiet CLI reader, 1 waiting (% of one core per reader) | 0.4 [0.3–0.4], n=3 | 0 [0–0], n=3 | Candidate median zero |
| Quiet PYTHON reader, 1 waiting (% of one core per reader) | 0.2 [0.09999–0.2], n=3 | 0 [0–0.09999], n=3 | Candidate median zero |
| Quiet PYTHON reader, 16 waiting (% of one core per reader) | 0.01875 [0.0125–0.03124], n=3 | 0.00625 [0–0.00625], n=3 | 67% less CPU |
| Quiet NODE reader, 1 waiting (% of one core per reader) | 0.2 [0.09997–0.2], n=3 | 0 [0–0], n=3 | Candidate median zero |
| Quiet NODE reader, 16 waiting (% of one core per reader) | 0.03124 [0.03124–0.03124], n=3 | 0 [0–0.00625], n=3 | Candidate median zero |

### Tagged messages

| Measure | baseline | candidate | Candidate change |
| --- | --- | --- | --- |
| CLI one tag replay (messages/s) | 494,759 [488,969–512,799], n=3 | 1,037,409 [963,110–1,037,816], n=3 | 2.1× faster |
| CLI one tag handoff (messages/s) | 747.25 [746.54–751.55], n=3 | 9,847 [9,821–11,952], n=3 | 13× faster |
| CLI two tags replay (messages/s) | 502,593 [485,038–505,125], n=3 | 1,060,058 [990,809–1,068,357], n=3 | 2.1× faster |
| CLI two tags handoff (messages/s) | 750.44 [747.97–751.67], n=3 | 10,219 [9,728–12,499], n=3 | 14× faster |
| RUST one tag replay (messages/s) | 1,035,996 [1,026,431–1,036,702], n=3 | 1,142,809 [1,114,733–1,167,955], n=3 | 10% faster |
| RUST one tag handoff (messages/s) | 175,784 [175,621–176,657], n=3 | 312,204 [310,842–312,699], n=3 | 78% faster |
| RUST two tags replay (messages/s) | 1,025,082 [990,558–1,031,647], n=3 | 1,117,896 [1,082,476–1,133,273], n=3 | 9.1% faster |
| RUST two tags handoff (messages/s) | 172,666 [170,455–174,225], n=3 | 308,100 [307,440–310,823], n=3 | 78% faster |
| PYTHON one tag replay (messages/s) | 219,460 [218,091–221,656], n=3 | 595,814 [586,220–599,718], n=3 | 2.7× faster |
| PYTHON one tag handoff (messages/s) | 55,511 [55,039–56,178], n=3 | 194,650 [193,446–196,611], n=3 | 3.5× faster |
| PYTHON two tags replay (messages/s) | 216,158 [215,933–216,615], n=3 | 578,001 [568,351–578,348], n=3 | 2.7× faster |
| PYTHON two tags handoff (messages/s) | 53,712 [53,686–54,573], n=3 | 193,460 [188,917–194,312], n=3 | 3.6× faster |
| NODE one tag replay (messages/s) | 202,872 [198,758–208,488], n=3 | 203,384 [196,929–205,890], n=3 | 0.3% faster |
| NODE one tag handoff (messages/s) | 58,009 [57,349–59,384], n=3 | 84,740 [84,659–86,066], n=3 | 46% faster |
| NODE two tags replay (messages/s) | 188,336 [186,511–188,437], n=3 | 165,257 [164,673–182,844], n=3 | 12% slower |
| NODE two tags handoff (messages/s) | 56,732 [56,333–56,979], n=3 | 81,021 [80,890–81,588], n=3 | 43% faster |
| ASYNC-PYTHON one tag replay (messages/s) | 219,810 [219,379–221,911], n=3 | 537,252 [536,007–538,486], n=3 | 2.4× faster |
| ASYNC-PYTHON one tag handoff (messages/s) | 55,395 [54,548–55,402], n=3 | 88,312 [86,338–88,518], n=3 | 59% faster |
| ASYNC-PYTHON two tags replay (messages/s) | 215,599 [210,464–218,313], n=3 | 512,996 [510,081–524,452], n=3 | 2.4× faster |
| ASYNC-PYTHON two tags handoff (messages/s) | 54,704 [54,267–54,882], n=3 | 86,691 [85,416–86,898], n=3 | 58% faster |
| C one tag replay (messages/s) | 867,168 [864,497–879,040], n=3 | 1,275,703 [1,145,025–1,277,381], n=3 | 47% faster |
| C one tag handoff (messages/s) | 122,696 [121,965–123,100], n=3 | 355,054 [353,173–356,764], n=3 | 2.9× faster |
| C two tags replay (messages/s) | 836,095 [814,720–844,377], n=3 | 1,191,670 [1,186,393–1,205,691], n=3 | 43% faster |
| C two tags handoff (messages/s) | 120,280 [119,233–121,906], n=3 | 347,173 [346,237–347,481], n=3 | 2.9× faster |
| GO one tag replay (messages/s) | 476,299 [475,914–484,663], n=3 | 494,421 [482,315–511,484], n=3 | 3.8% faster |
| GO one tag handoff (messages/s) | 82,896 [82,777–83,411], n=3 | 189,189 [188,171–189,823], n=3 | 2.3× faster |
| GO two tags replay (messages/s) | 458,804 [443,640–460,925], n=3 | 494,028 [487,986–496,735], n=3 | 7.7% faster |
| GO two tags handoff (messages/s) | 83,031 [82,191–83,909], n=3 | 185,916 [185,817–187,143], n=3 | 2.2× faster |
| CLI tag-filtered delivery p50 (ms) | 2.89 [1.85–4.53], n=3 | 0.64 [0.63–0.75], n=3 | 4.5× faster |
| CLI tag-filtered delivery p95 (ms) | 5.11 [2.69–5.79], n=3 | 0.73 [0.69–1.34], n=3 | 7× faster |
| CLI tag-filtered wait CPU (% of one core per reader) | 0.4 [0.3–0.4], n=3 | 0 [0–0], n=3 | Candidate median zero |
| PYTHON tag-filtered delivery p50 (ms) | 23.92 [11.42–26.39], n=3 | 0.91 [0.9–1], n=3 | 26× faster |
| PYTHON tag-filtered delivery p95 (ms) | 43.14 [32.55–43.34], n=3 | 1.06 [0.97–1.07], n=3 | 41× faster |
| PYTHON tag-filtered wait CPU (% of one core per reader) | 0.2 [0.2–0.3], n=3 | 0.09997 [0.09996–0.09997], n=3 | 50% less CPU |
| NODE tag-filtered delivery p50 (ms) | 27.27 [26.99–27.32], n=3 | 1.43 [1.32–1.49], n=3 | 19× faster |
| NODE tag-filtered delivery p95 (ms) | 41.82 [37.08–47.06], n=3 | 1.58 [1.39–1.59], n=3 | 27× faster |
| NODE tag-filtered wait CPU (% of one core per reader) | 0.4 [0.3–0.5], n=3 | 0.09996 [0–0.09997], n=3 | 75% less CPU |
| CLI fetch last 20 matches (ms) | 1.27 [1.26–1.29], n=3 | 0.69 [0.69–0.78], n=3 | 45% less time |

### Large text

| Measure | baseline | candidate | Candidate change |
| --- | --- | --- | --- |
| CLI 256 KiB text replay (messages/s) | 2,030 [2,008–2,070], n=3 | 2,319 [2,230–2,414], n=3 | 14% faster |
| CLI 256 KiB text handoff (messages/s) | 250.18 [246.32–251.31], n=3 | 574.29 [573.58–575.91], n=3 | 2.3× faster |
| RUST 256 KiB text replay (messages/s) | 5,769 [5,635–5,866], n=3 | 10,139 [9,818–10,291], n=3 | 76% faster |
| RUST 256 KiB text handoff (messages/s) | 2,622 [2,612–2,622], n=3 | 1,918 [1,903–1,919], n=3 | 27% slower |
| PYTHON 256 KiB text replay (messages/s) | 2,170 [2,159–2,174], n=3 | 7,028 [6,917–7,029], n=3 | 3.2× faster |
| PYTHON 256 KiB text handoff (messages/s) | 727.37 [726.03–728.82], n=3 | 2,391 [2,370–2,406], n=3 | 3.3× faster |
| NODE 256 KiB text replay (messages/s) | 1,656 [1,627–1,664], n=3 | 2,905 [2,848–2,955], n=3 | 75% faster |
| NODE 256 KiB text handoff (messages/s) | 497.24 [493.36–500.6], n=3 | 984.15 [978.99–988.47], n=3 | 98% faster |
| ASYNC-PYTHON 256 KiB text replay (messages/s) | 2,152 [2,147–2,174], n=3 | 5,178 [4,987–5,202], n=3 | 2.4× faster |
| ASYNC-PYTHON 256 KiB text handoff (messages/s) | 722.63 [719.05–724.03], n=3 | 1,757 [1,756–1,759], n=3 | 2.4× faster |
| C 256 KiB text replay (messages/s) | 3,298 [3,291–3,330], n=3 | 5,034 [3,674–5,065], n=3 | 53% faster |
| C 256 KiB text handoff (messages/s) | 1,354 [1,347–1,356], n=3 | 2,481 [2,474–2,511], n=3 | 83% faster |
| GO 256 KiB text replay (messages/s) | 1,907 [1,871–1,950], n=3 | 1,790 [1,781–1,794], n=3 | 6.1% slower |
| GO 256 KiB text handoff (messages/s) | 618.43 [615.25–620.84], n=3 | 1,225 [1,224–1,234], n=3 | 98% faster |
| CLI 256 KiB text delivery p50 (ms) | 10.86 [10.5–11.77], n=3 | 6.03 [5.82–6.19], n=3 | 44% less time |
| CLI 256 KiB text delivery p95 (ms) | 13.78 [13.35–13.93], n=3 | 6.63 [6.59–7.02], n=3 | 2.1× faster |
| CLI 256 KiB text wait CPU (% of one core per reader) | 0.83 [0.67–0.83], n=3 | 0.17 [0.17–0.17], n=3 | 80% less CPU |
| 256 KiB text in an 8 MiB pool (messages retained) | 29 [29–29], n=1 | 30 [30–30], n=1 | 1.03× as many |

Restore `release-scorecard-2.0.1/debian-arm64` for the complete tables and checked samples.

## Windows ARM64 VM

Windows 11 ARM64 VMware Fusion VM, build 26300, 3 vCPUs, 7 GiB, NTFS.

| Measure | baseline | candidate | Candidate change |
| --- | --- | --- | --- |
| Rust peak sustained feed and follow (messages/s) | 16,157 [15,934–16,167], n=3 | 458,559 [444,441–465,852], n=3 | 28× faster |
| CLI peak sustained pipe feed and follow (messages/s) | 12,546 [12,441–12,592], n=3 | 127,167 [124,387–127,304], n=3 | 10× faster |
| Waiting reader p50 (ms) | 24.34 [22.44–26.96], n=3 | 1.29 [1.26–1.32], n=3 | 19× faster |
| Waiting reader p95 (ms) | 50.18 [47.67–50.89], n=3 | 21.51 [1.67–22.79], n=3 | 2.3× faster |
| CLI feed process p50 (ms) | 15.88 [15.47–15.92], n=3 | 15.58 [15.53–15.88], n=3 | 1.9% less time |
| uvx cold start p50 (ms) | 1.3.0 only published an x64 Windows package | 1,382 [1,363–1,483], n=3 | — |
| npx cold start p50 (ms) | 1.3.0 only published an x64 Windows package | 3,988 [3,287–13,036], n=3 | — |
| MCP stdio feed call p50 (ms) | 0.18 [0.18–0.19], n=3 | 0.2 [0.2–0.21], n=3 | 9.8% longer |
| MCP HTTPS feed call p50 (ms) | 0.47 [0.47–0.49], n=3 | 0.42 [0.35–0.43], n=3 | 11% less time |
| Quiet CLI reader, 16 waiting (% of one core per reader) | 0.01953 [0–0.03906], n=3 | 0 [0–0.00976], n=3 | Candidate median zero |
| small JSON in a 1 MiB pool (messages retained) | 1,826 [1,826–1,826], n=1 | 3,173 [3,173–3,173], n=1 | 1.74× as many |
| agent handoff in a 1 MiB pool (messages retained) | 1,223 [1,223–1,223], n=1 | 1,763 [1,763–1,763], n=1 | 1.44× as many |
| Physical ARM board ingest, delivery and idle (board) | Physical board measurements are tracked separately | Physical board measurements are tracked separately | — |

| Measure | baseline | candidate | Candidate change |
| --- | --- | --- | --- |
| Rust one message at a time (messages/s) | 16,157 [15,934–16,167], n=3 | 13,308 [13,136–13,375], n=3 | 18% slower |
| Rust feed and follow in batches of 64 (messages/s) | 1.x has no Rust batch API | 458,559 [444,441–465,852], n=3 | — |
| Retained CI logs, local (s) | 0.82 [0.77–0.86], n=3 | 0.74 [0.73–1.07], n=3 | 10% less time |
| Retained CI logs, HTTPS (s) | 1.3.0 returned no HTTPS record within the 30-second read deadline | 1.55 [1.51–1.57], n=3 | — |
| 192 KiB PNG in a 64 MiB pool (messages retained) | 334 [334–334], n=1 | 251 [251–251], n=1 | 25% fewer |
| RUST 16 KiB text replay (messages/s) | 39,511 [39,203–41,805], n=3 | 15,177 [13,269–36,700], n=3 | 62% slower |
| PYTHON small JSON handoff (messages/s) | 13,084 [13,080–13,137], n=3 | 20,913 [20,724–21,343], n=3 | 60% faster |
| PYTHON small JSON feed call (calls/s) | 15,377 [15,371–15,440], n=3 | 28,646 [28,310–29,406], n=3 | 86% faster |
| PYTHON small JSON read call (calls/s) | 90,347 [88,473–93,353], n=3 | 87,015 [86,984–87,894], n=3 | 3.7% slower |
| NODE small JSON replay (messages/s) | 1.3.0 only published an x64 Windows package | 184,207 [183,285–184,675], n=3 | — |
| NODE small JSON feed call (calls/s) | — | 26,974 [26,226–27,154], n=3 | — |
| NODE small JSON read call (calls/s) | — | 93,445 [90,441–94,286], n=3 | — |
| GO small JSON replay (messages/s) | The Windows Go cgo binding has no supported SDK integration | The Windows Go cgo binding has no supported SDK integration | — |
| uvx warm start p50 (ms) | 1.3.0 only published an x64 Windows package | 286.03 [266.72–299.29], n=3 | — |
| npx warm start p50 (ms) | 1.3.0 only published an x64 Windows package | 732.29 [712.46–757.18], n=3 | — |
| Quiet CLI reader, 1 waiting (% of one core per reader) | 0 [0–0], n=3 | 0 [0–0], n=3 | Both medians zero |
| Quiet PYTHON reader, 1 waiting (% of one core per reader) | 0 [0–0], n=3 | 0 [0–0], n=3 | Both medians zero |
| Quiet PYTHON reader, 16 waiting (% of one core per reader) | 0 [0–0], n=3 | 0 [0–0], n=3 | Both medians zero |
| Quiet NODE reader, 1 waiting (% of one core per reader) | 1.3.0 only published an x64 Windows package | 0.31 [0–0.31], n=3 | — |
| Quiet NODE reader, 16 waiting (% of one core per reader) | 1.3.0 only published an x64 Windows package | 0.2 [0.11–0.35], n=3 | — |

### Tagged messages

| Measure | baseline | candidate | Candidate change |
| --- | --- | --- | --- |
| CLI one tag replay (messages/s) | 71,092 [70,584–72,624], n=3 | 324,317 [319,360–328,935], n=3 | 4.6× faster |
| CLI one tag handoff (messages/s) | 567.68 [547.98–579.31], n=3 | 6,687 [6,647–6,693], n=3 | 12× faster |
| CLI two tags replay (messages/s) | 68,335 [67,057–68,547], n=3 | 308,458 [296,528–316,622], n=3 | 4.5× faster |
| CLI two tags handoff (messages/s) | 574.69 [568.39–581.87], n=3 | 6,641 [6,639–6,741], n=3 | 12× faster |
| RUST one tag replay (messages/s) | 186,192 [167,637–190,216], n=3 | 526,401 [526,400–532,665], n=3 | 2.8× faster |
| RUST one tag handoff (messages/s) | 16,710 [16,593–16,882], n=3 | 22,493 [22,325–22,494], n=3 | 35% faster |
| RUST two tags replay (messages/s) | 188,704 [187,373–192,582], n=3 | 507,239 [505,814–513,326], n=3 | 2.7× faster |
| RUST two tags handoff (messages/s) | 16,686 [16,555–16,891], n=3 | 22,644 [22,473–22,691], n=3 | 36% faster |
| PYTHON one tag replay (messages/s) | 97,624 [97,010–99,896], n=3 | 332,311 [327,334–337,899], n=3 | 3.4× faster |
| PYTHON one tag handoff (messages/s) | 13,051 [13,013–13,253], n=3 | 20,898 [20,633–20,916], n=3 | 60% faster |
| PYTHON two tags replay (messages/s) | 98,204 [98,077–98,365], n=3 | 318,963 [316,503–319,491], n=3 | 3.2× faster |
| PYTHON two tags handoff (messages/s) | 12,975 [12,975–13,342], n=3 | 20,789 [20,733–20,875], n=3 | 60% faster |
| NODE one tag replay (messages/s) | 1.3.0 only published an x64 Windows package | 113,960 [112,154–116,161], n=3 | — |
| NODE one tag handoff (messages/s) | 1.3.0 only published an x64 Windows package | 18,295 [18,263–18,431], n=3 | — |
| NODE two tags replay (messages/s) | 1.3.0 only published an x64 Windows package | 102,463 [101,769–105,056], n=3 | — |
| NODE two tags handoff (messages/s) | 1.3.0 only published an x64 Windows package | 18,084 [17,941–18,105], n=3 | — |
| ASYNC-PYTHON one tag replay (messages/s) | 100,288 [99,650–100,916], n=3 | 324,755 [317,261–329,483], n=3 | 3.2× faster |
| ASYNC-PYTHON one tag handoff (messages/s) | 13,078 [13,071–13,236], n=3 | 12,748 [12,718–13,247], n=3 | 2.5% slower |
| ASYNC-PYTHON two tags replay (messages/s) | 98,024 [95,857–98,540], n=3 | 315,398 [311,115–316,653], n=3 | 3.2× faster |
| ASYNC-PYTHON two tags handoff (messages/s) | 13,275 [12,967–13,325], n=3 | 12,941 [12,751–12,941], n=3 | 2.5% slower |
| C one tag replay (messages/s) | 185,011 [180,981–189,112], n=3 | 582,698 [568,542–585,325], n=3 | 3.1× faster |
| C one tag handoff (messages/s) | 14,837 [14,607–14,866], n=3 | 20,509 [20,036–21,495], n=3 | 38% faster |
| C two tags replay (messages/s) | 166,957 [156,019–173,112], n=3 | 516,231 [499,964–523,883], n=3 | 3.1× faster |
| C two tags handoff (messages/s) | 13,909 [13,677–14,334], n=3 | 19,714 [19,285–20,143], n=3 | 42% faster |
| GO one tag replay (messages/s) | The Windows Go cgo binding has no supported SDK integration | The Windows Go cgo binding has no supported SDK integration | — |
| GO one tag handoff (messages/s) | The Windows Go cgo binding has no supported SDK integration | The Windows Go cgo binding has no supported SDK integration | — |
| GO two tags replay (messages/s) | The Windows Go cgo binding has no supported SDK integration | The Windows Go cgo binding has no supported SDK integration | — |
| GO two tags handoff (messages/s) | The Windows Go cgo binding has no supported SDK integration | The Windows Go cgo binding has no supported SDK integration | — |
| NODE tag-filtered delivery p50 (ms) | 1.3.0 only published an x64 Windows package | 3.46 [2.97–3.57], n=3 | — |
| NODE tag-filtered delivery p95 (ms) | 1.3.0 only published an x64 Windows package | 4.09 [3.88–8.31], n=3 | — |
| CLI tag-filtered delivery p50 (ms) | 18.44 [7.23–26.98], n=3 | 1.67 [1.59–2.41], n=3 | 11× faster |
| CLI tag-filtered delivery p95 (ms) | 31.87 [29.73–35.88], n=3 | 2.64 [1.95–2.81], n=3 | 12× faster |
| CLI tag-filtered wait CPU (% of one core per reader) | 0.31 [0.31–0.31], n=3 | 0.16 [0.16–0.47], n=3 | 50% less CPU |
| PYTHON tag-filtered delivery p50 (ms) | 28.39 [20.07–30.78], n=3 | 2.09 [2.01–2.29], n=3 | 14× faster |
| PYTHON tag-filtered delivery p95 (ms) | 41.52 [32.87–42.48], n=3 | 2.58 [2.09–2.8], n=3 | 16× faster |
| PYTHON tag-filtered wait CPU (% of one core per reader) | 0 [0–0], n=3 | 0 [0–0], n=3 | Both medians zero |
| CLI fetch last 20 matches (ms) | 22.37 [21.75–22.48], n=3 | 17.98 [17.98–18.32], n=3 | 20% less time |
| NODE tag-filtered wait CPU (% of one core per reader) | — | 0.62 [0.16–0.78], n=3 | — |

### Large text

| Measure | baseline | candidate | Candidate change |
| --- | --- | --- | --- |
| CLI 256 KiB text replay (messages/s) | 429.13 [422.57–440.14], n=3 | 802.23 [800.66–840.36], n=3 | 87% faster |
| CLI 256 KiB text handoff (messages/s) | 95.01 [94.62–95.37], n=3 | 234.09 [234.03–234.94], n=3 | 2.5× faster |
| RUST 256 KiB text replay (messages/s) | 3,021 [2,987–3,073], n=3 | 3,909 [3,879–3,922], n=3 | 29% faster |
| RUST 256 KiB text handoff (messages/s) | 1,420 [1,238–1,423], n=3 | 1,300 [1,279–1,302], n=3 | 8.5% slower |
| PYTHON 256 KiB text replay (messages/s) | 299.32 [298.62–477.63], n=3 | 1,114 [1,097–1,139], n=3 | 3.7× faster |
| PYTHON 256 KiB text handoff (messages/s) | 358.5 [124.14–398.66], n=3 | 1,095 [1,043–1,102], n=3 | 3.1× faster |
| NODE 256 KiB text replay (messages/s) | 1.3.0 only published an x64 Windows package | 872.99 [824.62–881.52], n=3 | — |
| NODE 256 KiB text handoff (messages/s) | 1.3.0 only published an x64 Windows package | 488.86 [474.1–506.87], n=3 | — |
| ASYNC-PYTHON 256 KiB text replay (messages/s) | 577.92 [285.98–597.46], n=3 | 1,043 [950.51–1,058], n=3 | 80% faster |
| ASYNC-PYTHON 256 KiB text handoff (messages/s) | 343.53 [220.23–362.76], n=3 | 862.63 [858.73–912.15], n=3 | 2.5× faster |
| C 256 KiB text replay (messages/s) | 1,873 [1,393–1,896], n=3 | 2,748 [2,743–2,763], n=3 | 47% faster |
| C 256 KiB text handoff (messages/s) | 850.34 [846.42–856.17], n=3 | 1,342 [1,320–1,342], n=3 | 58% faster |
| GO 256 KiB text replay (messages/s) | The Windows Go cgo binding has no supported SDK integration | The Windows Go cgo binding has no supported SDK integration | — |
| GO 256 KiB text handoff (messages/s) | The Windows Go cgo binding has no supported SDK integration | The Windows Go cgo binding has no supported SDK integration | — |
| CLI 256 KiB text delivery p50 (ms) | 45.48 [41.26–46.87], n=3 | 14.17 [13.82–14.56], n=3 | 3.2× faster |
| CLI 256 KiB text delivery p95 (ms) | 66.59 [64.09–71.21], n=3 | 21.4 [20.58–22.41], n=3 | 3.1× faster |
| CLI 256 KiB text wait CPU (% of one core per reader) | 2.84 [2.32–3.1], n=3 | 1.3 [0.26–1.56], n=3 | 54% less CPU |
| 256 KiB text in an 8 MiB pool (messages retained) | 29 [29–29], n=1 | 30 [30–30], n=1 | 1.03× as many |

Restore `release-scorecard-2.0.1/windows-arm64` for the complete tables and checked samples.

## Capped Debian ARM64 VM

Debian 13 ARM64 VMware Fusion VM, ext4, Plasmite on 25% of guest CPU 2 with 512 MiB, verifier on guest CPU 3.

| Measure | baseline | candidate | Candidate change |
| --- | --- | --- | --- |
| MCP HTTPS feed call p50 (ms) | 0.19 [0.13–0.19], n=3 | 0.13 [0.11–0.14], n=3 | 30% less time |

| Measure | baseline | candidate | Candidate change |
| --- | --- | --- | --- |
| Retained CI logs, local (s) | 1.29 [1.16–1.31], n=3 | 0.43 [0.41–0.43], n=3 | 3× faster |
| Verifier CPU time, local (ms) | 431.22 [388.67–433.72], n=3 | 357.01 [352.3–357.84], n=3 | 17% less time |
| Server and reader CPU time, local (ms) | 310 [290–320], n=3 | 90 [90–100], n=3 | 3.4× faster |
| Retained CI logs, HTTPS (s) | 9.01 [8.49–9.67], n=3 | 1.89 [1.88–1.9], n=3 | 4.8× faster |
| Verifier CPU time, HTTPS (ms) | 625.03 [608.43–643.47], n=3 | 469.2 [469.07–469.9], n=3 | 25% less time |
| Server and reader CPU time, HTTPS (ms) | 2,220 [2,070–2,380], n=3 | 450 [450–460], n=3 | 4.9× faster |

The verifier checked every record on a separate guest CPU, outside the Plasmite quota. The tables separate its CPU time from the server and reader process CPU time. The scope allowed 512 MiB and completed without an out-of-memory kill.

The package-runner tests used the same CPU and memory limits. They checked the version each time the CLI launched.

| Measure | baseline | candidate | Candidate change |
| --- | --- | --- | --- |
| uvx cold start p50 (ms) | 1.3.0 PyPI has no Linux ARM64 wheel | 1,409 [1,308–1,678], n=3 | — |
| uvx warm start p50 (ms) | 1.3.0 PyPI has no Linux ARM64 wheel | 182.44 [106.81–183.11], n=3 | — |
| npx cold start p50 (ms) | 1.3.0 npm has no Linux ARM64 CLI | 5,096 [4,597–6,606], n=3 | — |
| npx warm start p50 (ms) | 1.3.0 npm has no Linux ARM64 CLI | 999.85 [897.95–1,103], n=3 | — |

Restore `release-scorecard-2.0.1/debian-capped` for the complete tables and checked samples.

Restore `release-scorecard-2.0.1/startup-debian-capped` for the package-runner samples.
