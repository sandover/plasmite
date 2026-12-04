# Release scorecard for 1.3.0 and 2.0.1

Three matched rounds compare Plasmite 1.3.0 (`04db8c01`) with the 2.0.1 candidate (`a43117e6`) from [build-only run 46991898510](https://github.com/sandover/plasmite/actions/runs/46991898510). The Mac runs on physical hardware. The Debian and Windows guests run under VMware Fusion on that Mac. The tables show the median, range, and number of rounds. For capacity, we check one full pool per build and size. Lower is better for time, waiting CPU, and dropped messages.

The candidate uses the SDK, Python wheel and npm package from the same build run. The 1.3.0 ARM64 Python guests and Debian Node use builds from their release tag.

The Mac and its guests took turns. Build and test work finished before measurements began. The Windows VM remained on during the Mac run, with routine background desktop activity.

The package-runner rows use three rounds of fresh and cached launches of the published 2.0.1 packages from [release build 47014187541](https://github.com/sandover/plasmite/actions/runs/47014187541). The catalog stores these trials separately.

In the local latency test, one CLI sends five messages per second. The clock starts at feed and stops after a waiting reader checks the payload. The Wi-Fi delivery clock starts on the sending Mac and includes an acknowledgement from the checking Mac. Bare TCP echo runs at the same ten messages per second as LAN delivery, once per round.

[Workloads and commands](scorecard.md) · [Evidence catalog](catalog.json) · [Restore instructions](benchmarking.md)

Each cell gives the median, observed range and number of rounds. For idle CPU, zero means the operating system recorded no CPU time in at least half the windows. An unsettled row has enough spread that more rounds could change its conclusion. "At least" compares the closest rounds of the two builds when one build's range is too wide to trust its median.

The Rust peak rows compare the fastest method each build offers: 1.3.0 feeds one message at a time, and 2.0.1 feeds batches of 64.

## Mac

Physical Mac, Apple M5 Pro (Mac17,9), macOS 27.2.1, 48 GiB, APFS.

The LAN peer was a physical Apple M3 MacBook Air (Mac15,12) on macOS 27.2.1. Both Macs used Wi-Fi.

### Headline numbers

| Measure | 1.3.0 | 2.0.1 | Change |
| --- | --- | --- | --- |
| Rust peak sustained feed and follow (messages/s) | 90,864 [90,738–94,053], n=3 | 692,137 [686,813–730,188], n=3 | 7.6× faster |
| CLI peak sustained pipe feed and follow (messages/s) | 65,427 [64,912–66,197], n=3 | 915,229 [877,354–924,591], n=3 | 14× faster |
| Waiting reader p50 (ms) | 31.3 [20.3–33.5], n=3 | 0.455 [0.451–0.486], n=3 | At least 42× faster |
| Waiting reader p95 (ms) | 56.5 [55.3–57.6], n=3 | 0.561 [0.559–0.583], n=3 | 101× faster |
| CLI feed process p50 (ms) | 3.97 [3.96–3.97], n=3 | 3.09 [3.04–3.12], n=3 | 22% less time |
| uvx cold start p50 (ms) | 1,690 [1,154–1,822], n=3 | 1,393 [1,384–1,487], n=3 | Unsettled |
| npx cold start p50 (ms) | 2,576 [2,157–2,840], n=3 | 3,603 [3,541–3,665], n=3 | 40% longer |
| MCP stdio feed call p50 (ms) | 0.054 [0.0537–0.0553], n=3 | 0.0624 [0.0512–0.0643], n=3 | Unsettled |
| MCP HTTPS feed call p50 (ms) | 0.237 [0.231–0.26], n=3 | 0.237 [0.233–0.27], n=3 | 0.1% longer |
| LAN HTTPS delivery round trip p50 (ms) | 46.7 [46.2–49.7], n=3 | 12 [11.3–12.8], n=3 | 3.9× faster |
| LAN HTTPS delivery round trip p95 (ms) | 157 [146–198], n=3 | 122 [120–124], n=3 | 22% less time |
| LAN UDP delivery round trip p95 (ms) | 165 [159–176], n=3 | 127 [111–132], n=3 | 23% less time |
| LAN HTTPS catch-up p50 (ms) | 251 [175–304], n=3 | 249 [92.5–294], n=3 | Unsettled |
| Quiet CLI reader, 16 waiting (% of one core per reader) | 0.0497 [0.0439–0.0507], n=3 | 0.0035 [0.00348–0.0035], n=3 | 93% less CPU |
| small JSON in a 1 MiB pool (messages retained) | 1,826 [1,826–1,826], n=1 | 3,173 [3,173–3,173], n=1 | 1.74× as many |
| agent handoff in a 1 MiB pool (messages retained) | 1,223 [1,223–1,223], n=1 | 1,763 [1,763–1,763], n=1 | 1.44× as many |

### Bare Wi-Fi round trip

| Measure | Network only |
| --- | --- |
| LAN TCP echo p50 (ms) | 9.71 [8.99–11.3], n=3 |
| LAN TCP echo p95 (ms) | 136 [134–140], n=3 |

The link varied too widely to compare the time to fetch a full pool. Both builds completed every fetch.

### Small messages, logs, startup, quiet readers and Wi-Fi checks

| Measure | 1.3.0 | 2.0.1 | Change |
| --- | --- | --- | --- |
| Rust one message at a time (messages/s) | 90,864 [90,738–94,053], n=3 | 182,063 [182,059–185,378], n=3 | 2× faster |
| Retained CI logs, local (s) | 0.307 [0.307–0.311], n=3 | 0.337 [0.336–0.339], n=3 | 9.8% longer |
| Retained CI logs, HTTPS (s) | 0.562 [0.547–0.569], n=3 | 0.38 [0.371–0.381], n=3 | 32% less time |
| 192 KiB PNG in a 64 MiB pool (messages retained) | 334 [334–334], n=1 | 251 [251–251], n=1 | 25% fewer |
| Rust 16 KiB text replay (messages/s) | 129,146 [126,572–131,382], n=3 | 137,665 [136,161–138,735], n=3 | 6.6% faster |
| Python small JSON handoff (messages/s) | 47,829 [47,820–48,092], n=3 | 159,346 [157,266–159,378], n=3 | 3.3× faster |
| Python small JSON feed call (calls/s) | 61,682 [61,640–61,866], n=3 | 276,129 [272,336–277,507], n=3 | 4.5× faster |
| Python small JSON read call (calls/s) | 224,718 [224,033–227,447], n=3 | 599,202 [598,924–603,511], n=3 | 2.7× faster |
| Node small JSON replay (messages/s) | 212,632 [212,128–215,734], n=3 | 335,309 [327,397–337,542], n=3 | 58% faster |
| Node small JSON feed call (calls/s) | 62,615 [60,592–62,920], n=3 | 166,907 [162,480–167,229], n=3 | 2.7× faster |
| Node small JSON read call (calls/s) | 227,172 [226,883–229,086], n=3 | 332,548 [324,240–332,791], n=3 | 46% faster |
| Go small JSON replay (messages/s) | 382,630 [380,926–388,514], n=3 | 524,847 [511,389–526,433], n=3 | 37% faster |
| uvx warm start p50 (ms) | 65.1 [64.1–65.1], n=3 | 61.6 [61.6–62.7], n=3 | 5.4% less time |
| npx warm start p50 (ms) | 459 [410–478], n=3 | 465 [451–493], n=3 | 1.4% longer |
| Quiet CLI reader, 1 waiting (% of one core per reader) | 0.0718 [0.0709–0.0777], n=3 | 0.00459 [0.00448–0.00567], n=3 | 94% less CPU |
| Quiet Python reader, 1 waiting (% of one core per reader) | 0.0752 [0.0743–0.0777], n=3 | 0.00616 [0.00534–0.00672], n=3 | 92% less CPU |
| Quiet Python reader, 16 waiting (% of one core per reader) | 0.0492 [0.0481–0.0508], n=3 | 0.00329 [0.00284–0.00343], n=3 | 93% less CPU |
| Quiet Node reader, 1 waiting (% of one core per reader) | 0.077 [0.0753–0.0783], n=3 | 0.00615 [0.00587–0.00615], n=3 | 92% less CPU |
| Quiet Node reader, 16 waiting (% of one core per reader) | 0.0487 [0.0477–0.05], n=3 | 0.00339 [0.00331–0.00372], n=3 | 93% less CPU |
| LAN HTTPS delivery round trip: missing (messages) | 0 [0–0], n=3 | 0 [0–0], n=3 | Same |
| LAN HTTPS delivery round trip: duplicates (messages) | 0 [0–0], n=3 | 0 [0–0], n=3 | Same |
| LAN HTTPS delivery round trip: reordered (messages) | 0 [0–0], n=3 | 0 [0–0], n=3 | Same |
| LAN UDP delivery round trip p50 (ms) | 42.2 [40.7–51.1], n=3 | 10.1 [9.84–11.3], n=3 | 4.2× faster |
| LAN UDP delivery round trip: missing (messages) | 0 [0–0], n=3 | 0 [0–0], n=3 | Same |
| LAN UDP delivery round trip: duplicates (messages) | 0 [0–0], n=3 | 0 [0–0], n=3 | Same |
| LAN UDP delivery round trip: reordered (messages) | 0 [0–0], n=3 | 0 [0–0], n=3 | Same |

### Tagged messages

| Measure | 1.3.0 | 2.0.1 | Change |
| --- | --- | --- | --- |
| CLI one tag replay (messages/s) | 364,499 [361,756–365,256], n=3 | 858,854 [856,164–860,380], n=3 | 2.4× faster |
| CLI one tag handoff (messages/s) | 655 [636–662], n=3 | 30,310 [29,197–36,253], n=3 | 46× faster |
| CLI two tags replay (messages/s) | 352,278 [341,650–385,732], n=3 | 825,455 [798,117–841,896], n=3 | 2.3× faster |
| CLI two tags handoff (messages/s) | 663 [661–664], n=3 | 29,808 [29,371–37,421], n=3 | 45× faster |
| Rust one tag replay (messages/s) | 845,111 [840,307–855,870], n=3 | 991,449 [989,318–992,104], n=3 | 17% faster |
| Rust one tag handoff (messages/s) | 80,839 [79,520–82,234], n=3 | 214,180 [212,971–217,431], n=3 | 2.6× faster |
| Rust two tags replay (messages/s) | 800,398 [796,813–817,482], n=3 | 943,031 [941,163–950,062], n=3 | 18% faster |
| Rust two tags handoff (messages/s) | 81,821 [81,232–82,473], n=3 | 206,801 [205,640–210,128], n=3 | 2.5× faster |
| Python one tag replay (messages/s) | 219,729 [219,609–219,882], n=3 | 530,047 [525,045–533,597], n=3 | 2.4× faster |
| Python one tag handoff (messages/s) | 46,656 [46,262–46,713], n=3 | 152,831 [152,219–153,452], n=3 | 3.3× faster |
| Python two tags replay (messages/s) | 212,418 [211,924–213,241], n=3 | 504,993 [504,057–519,063], n=3 | 2.4× faster |
| Python two tags handoff (messages/s) | 46,069 [45,876–46,230], n=3 | 150,128 [147,628–150,805], n=3 | 3.3× faster |
| Node one tag replay (messages/s) | 196,732 [195,986–199,721], n=3 | 227,947 [227,817–228,681], n=3 | 16% faster |
| Node one tag handoff (messages/s) | 46,120 [45,868–46,341], n=3 | 84,012 [83,033–85,000], n=3 | 82% faster |
| Node two tags replay (messages/s) | 186,901 [185,570–187,021], n=3 | 210,997 [199,898–215,306], n=3 | 13% faster |
| Node two tags handoff (messages/s) | 44,238 [44,016–44,463], n=3 | 77,845 [77,491–78,186], n=3 | 76% faster |
| Python (asyncio) one tag replay (messages/s) | 217,452 [217,407–217,957], n=3 | 437,692 [435,352–449,090], n=3 | 2× faster |
| Python (asyncio) one tag handoff (messages/s) | 45,959 [45,463–46,549], n=3 | 65,852 [64,295–67,286], n=3 | 43% faster |
| Python (asyncio) two tags replay (messages/s) | 213,818 [210,769–214,619], n=3 | 428,672 [425,620–433,371], n=3 | 2× faster |
| Python (asyncio) two tags handoff (messages/s) | 45,361 [41,658–45,569], n=3 | 64,078 [61,895–66,691], n=3 | 41% faster |
| C one tag replay (messages/s) | 648,779 [631,029–714,942], n=3 | 1,086,788 [1,083,424–1,098,987], n=3 | 68% faster |
| C one tag handoff (messages/s) | 76,850 [70,630–77,710], n=3 | 249,920 [249,581–250,027], n=3 | 3.3× faster |
| C two tags replay (messages/s) | 675,154 [603,891–678,097], n=3 | 1,031,992 [1,028,051–1,039,655], n=3 | 53% faster |
| C two tags handoff (messages/s) | 76,047 [76,022–76,275], n=3 | 241,563 [239,390–242,702], n=3 | 3.2× faster |
| Go one tag replay (messages/s) | 390,431 [382,337–392,779], n=3 | 482,801 [482,406–483,652], n=3 | 24% faster |
| Go one tag handoff (messages/s) | 61,669 [61,573–62,014], n=3 | 149,971 [149,921–150,748], n=3 | 2.4× faster |
| Go two tags replay (messages/s) | 353,828 [337,919–364,218], n=3 | 460,616 [454,497–461,561], n=3 | 30% faster |
| Go two tags handoff (messages/s) | 60,046 [60,043–60,178], n=3 | 147,580 [146,728–148,661], n=3 | 2.5× faster |
| CLI tag-filtered delivery p50 (ms) | 41.2 [33.7–45.9], n=3 | 0.569 [0.509–0.602], n=3 | 72× faster |
| CLI tag-filtered delivery p95 (ms) | 53 [43.1–57.1], n=3 | 0.707 [0.599–0.729], n=3 | 75× faster |
| CLI tag-filtered wait CPU (% of one core per reader) | 0.152 [0.147–0.158], n=3 | 0.0294 [0.029–0.032], n=3 | 81% less CPU |
| Python tag-filtered delivery p50 (ms) | 35.9 [28.6–36.4], n=3 | 0.71 [0.666–0.975], n=3 | 51× faster |
| Python tag-filtered delivery p95 (ms) | 45.9 [42.3–58.6], n=3 | 0.963 [0.784–1.17], n=3 | 48× faster |
| Python tag-filtered wait CPU (% of one core per reader) | 0.201 [0.197–0.208], n=3 | 0.0496 [0.0486–0.058], n=3 | 75% less CPU |
| Node tag-filtered delivery p50 (ms) | 27.4 [8.31–37.5], n=3 | 1.04 [0.963–1.12], n=3 | At least 7.4× faster |
| Node tag-filtered delivery p95 (ms) | 55.4 [37.1–56.8], n=3 | 1.3 [1.06–1.47], n=3 | At least 25× faster |
| Node tag-filtered wait CPU (% of one core per reader) | 0.375 [0.36–0.388], n=3 | 0.0788 [0.0772–0.0928], n=3 | 79% less CPU |
| CLI fetch last 20 matches (ms) | 5.7 [5.24–6.11], n=3 | 4.07 [3.94–4.33], n=3 | 28% less time |

### Large text

| Measure | 1.3.0 | 2.0.1 | Change |
| --- | --- | --- | --- |
| CLI 256 KiB text replay (messages/s) | 1,985 [1,878–2,005], n=3 | 2,072 [2,061–2,168], n=3 | 4.4% faster |
| CLI 256 KiB text handoff (messages/s) | 200 [200–201], n=3 | 698 [693–701], n=3 | 3.5× faster |
| Rust 256 KiB text replay (messages/s) | 5,581 [5,359–5,625], n=3 | 9,742 [9,716–9,754], n=3 | 75% faster |
| Rust 256 KiB text handoff (messages/s) | 2,609 [2,575–2,611], n=3 | 2,247 [2,241–2,269], n=3 | 14% slower |
| Python 256 KiB text replay (messages/s) | 1,796 [1,736–1,872], n=3 | 6,358 [6,328–6,365], n=3 | 3.5× faster |
| Python 256 KiB text handoff (messages/s) | 580 [578–586], n=3 | 2,335 [2,322–2,348], n=3 | 4× faster |
| Node 256 KiB text replay (messages/s) | 1,675 [1,667–1,691], n=3 | 3,909 [3,793–3,911], n=3 | 2.3× faster |
| Node 256 KiB text handoff (messages/s) | 667 [660–671], n=3 | 1,361 [1,317–1,376], n=3 | 2× faster |
| Python (asyncio) 256 KiB text replay (messages/s) | 1,798 [1,753–1,840], n=3 | 4,705 [4,686–4,785], n=3 | 2.6× faster |
| Python (asyncio) 256 KiB text handoff (messages/s) | 595 [570–595], n=3 | 1,795 [1,795–1,865], n=3 | 3× faster |
| C 256 KiB text replay (messages/s) | 3,097 [3,076–3,100], n=3 | 6,336 [6,106–6,375], n=3 | 2× faster |
| C 256 KiB text handoff (messages/s) | 1,267 [1,264–1,270], n=3 | 2,635 [2,628–2,647], n=3 | 2.1× faster |
| Go 256 KiB text replay (messages/s) | 1,832 [1,816–1,868], n=3 | 1,660 [1,528–1,718], n=3 | 9.4% slower |
| Go 256 KiB text handoff (messages/s) | 594 [569–608], n=3 | 1,182 [1,164–1,216], n=3 | 99% faster |
| CLI 256 KiB text delivery p50 (ms) | 31.2 [28.8–37.8], n=3 | 5.02 [4.74–5.12], n=3 | 6.2× faster |
| CLI 256 KiB text delivery p95 (ms) | 60.3 [56.8–61.2], n=3 | 6.06 [5.46–6.12], n=3 | 9.9× faster |
| CLI 256 KiB text wait CPU (% of one core per reader) | 0.575 [0.563–0.608], n=3 | 0.217 [0.217–0.22], n=3 | 62% less CPU |
| 256 KiB text in an 8 MiB pool (messages retained) | 29 [29–29], n=1 | 30 [30–30], n=1 | 1.03× as many |

Restore `release-scorecard-2.0.1/mac` and `release-scorecard-2.0.1/startup-mac` for the checked samples.

### Wi-Fi catch-up recheck

Eight alternating pairs on December 3 used the same two Macs and verified every retained record in each full 1 MiB pool.

| Measure | 1.3.0 | 2.0.1 | Change |
| --- | --- | --- | --- |
| Fetch a full pool over Wi-Fi (ms) | 158 [137–318], n=8 | 215 [126–306], n=8 | Unsettled |

Each release had fetches above and below 200 ms. The spread leaves the catch-up comparison open. Restore `release-scorecard-2.0.1/mac-wifi-recheck` for the checked samples.

## Debian ARM64 VM

Debian 13 ARM64 VMware Fusion VM, kernel 6.12.118+deb13-arm64, 4 vCPUs, 8 GiB, ext4, uncapped by the harness.

### Headline numbers

| Measure | 1.3.0 | 2.0.1 | Change |
| --- | --- | --- | --- |
| Rust peak sustained feed and follow (messages/s) | 114,733 [114,716–114,807], n=3 | 859,979 [853,438–865,982], n=3 | 7.5× faster |
| CLI peak sustained pipe feed and follow (messages/s) | 84,605 [84,079–85,608], n=3 | 564,008 [511,141–605,245], n=3 | 6.7× faster |
| Waiting reader p50 (ms) | 3.97 [3.3–4.01], n=3 | 0.551 [0.545–0.63], n=3 | 7.2× faster |
| Waiting reader p95 (ms) | 5.88 [5.4–6.13], n=3 | 0.72 [0.683–0.763], n=3 | 8.2× faster |
| CLI feed process p50 (ms) | 0.393 [0.389–0.405], n=3 | 0.389 [0.383–0.39], n=3 | 0.8% less time |
| uvx cold start p50 (ms) | 1.3.0 PyPI has no Linux ARM64 wheel | 1,249 [1,145–1,414], n=3 | — |
| npx cold start p50 (ms) | 1.3.0 npm has no Linux ARM64 CLI | 3,085 [2,490–3,153], n=3 | — |
| MCP stdio feed call p50 (ms) | 0.0571 [0.0567–0.058], n=3 | 0.0793 [0.0772–0.0803], n=3 | 39% longer |
| MCP HTTPS feed call p50 (ms) | 0.262 [0.218–0.269], n=3 | 0.209 [0.203–0.21], n=3 | 20% less time |
| Quiet CLI reader, 16 waiting (% of one core per reader) | 0.15 [0.137–0.162], n=3 | 0 [0–0], n=3 | Too low to measure |
| small JSON in a 1 MiB pool (messages retained) | 1,826 [1,826–1,826], n=1 | 3,173 [3,173–3,173], n=1 | 1.74× as many |
| agent handoff in a 1 MiB pool (messages retained) | 1,223 [1,223–1,223], n=1 | 1,763 [1,763–1,763], n=1 | 1.44× as many |

### Small messages, logs, startup and quiet readers

| Measure | 1.3.0 | 2.0.1 | Change |
| --- | --- | --- | --- |
| Rust one message at a time (messages/s) | 114,733 [114,716–114,807], n=3 | 211,984 [211,984–213,126], n=3 | 85% faster |
| Retained CI logs, local (s) | 0.285 [0.276–0.301], n=3 | 0.317 [0.315–0.319], n=3 | 11% longer |
| Retained CI logs, HTTPS (s) | 0.429 [0.355–0.519], n=3 | 0.368 [0.367–0.376], n=3 | Unsettled |
| 192 KiB PNG in a 64 MiB pool (messages retained) | 334 [334–334], n=1 | 251 [251–251], n=1 | 25% fewer |
| Rust 16 KiB text replay (messages/s) | 167,433 [165,776–172,323], n=3 | 150,107 [147,134–150,267], n=3 | 10% slower |
| Python small JSON handoff (messages/s) | 56,824 [56,284–57,379], n=3 | 201,826 [199,293–202,185], n=3 | 3.6× faster |
| Python small JSON feed call (calls/s) | 77,559 [76,885–78,866], n=3 | 379,948 [378,853–385,214], n=3 | 4.9× faster |
| Python small JSON read call (calls/s) | 223,059 [221,985–224,918], n=3 | 691,348 [682,865–702,791], n=3 | 3.1× faster |
| Node small JSON replay (messages/s) | 222,224 [212,959–223,715], n=3 | 314,098 [305,364–315,946], n=3 | 41% faster |
| Node small JSON feed call (calls/s) | 86,244 [84,366–87,432], n=3 | 187,651 [184,925–188,995], n=3 | 2.2× faster |
| Node small JSON read call (calls/s) | 240,618 [231,254–243,480], n=3 | 344,370 [335,750–345,905], n=3 | 43% faster |
| Go small JSON replay (messages/s) | 505,017 [501,922–524,453], n=3 | 541,938 [539,251–543,445], n=3 | 7.3% faster |
| uvx warm start p50 (ms) | 1.3.0 PyPI has no Linux ARM64 wheel | 27.3 [26.2–28.4], n=3 | — |
| npx warm start p50 (ms) | 1.3.0 npm has no Linux ARM64 CLI | 353 [311–356], n=3 | — |
| Quiet CLI reader, 1 waiting (% of one core per reader) | 0.4 [0.3–0.4], n=3 | 0 [0–0], n=3 | Too low to measure |
| Quiet Python reader, 1 waiting (% of one core per reader) | 0.2 [0.1–0.2], n=3 | 0 [0–0.1], n=3 | Too low to measure |
| Quiet Python reader, 16 waiting (% of one core per reader) | 0.0187 [0.0125–0.0312], n=3 | 0.00625 [0–0.00625], n=3 | 67% less CPU |
| Quiet Node reader, 1 waiting (% of one core per reader) | 0.2 [0.1–0.2], n=3 | 0 [0–0], n=3 | Too low to measure |
| Quiet Node reader, 16 waiting (% of one core per reader) | 0.0312 [0.0312–0.0312], n=3 | 0 [0–0.00625], n=3 | Too low to measure |

### Tagged messages

| Measure | 1.3.0 | 2.0.1 | Change |
| --- | --- | --- | --- |
| CLI one tag replay (messages/s) | 494,759 [488,969–512,799], n=3 | 1,037,409 [963,110–1,037,816], n=3 | 2.1× faster |
| CLI one tag handoff (messages/s) | 747 [747–752], n=3 | 9,847 [9,821–11,952], n=3 | 13× faster |
| CLI two tags replay (messages/s) | 502,593 [485,038–505,125], n=3 | 1,060,058 [990,809–1,068,357], n=3 | 2.1× faster |
| CLI two tags handoff (messages/s) | 750 [748–752], n=3 | 10,219 [9,728–12,499], n=3 | 14× faster |
| Rust one tag replay (messages/s) | 1,035,996 [1,026,431–1,036,702], n=3 | 1,142,809 [1,114,733–1,167,955], n=3 | 10% faster |
| Rust one tag handoff (messages/s) | 175,784 [175,621–176,657], n=3 | 312,204 [310,842–312,699], n=3 | 78% faster |
| Rust two tags replay (messages/s) | 1,025,082 [990,558–1,031,647], n=3 | 1,117,896 [1,082,476–1,133,273], n=3 | 9.1% faster |
| Rust two tags handoff (messages/s) | 172,666 [170,455–174,225], n=3 | 308,100 [307,440–310,823], n=3 | 78% faster |
| Python one tag replay (messages/s) | 219,460 [218,091–221,656], n=3 | 595,814 [586,220–599,718], n=3 | 2.7× faster |
| Python one tag handoff (messages/s) | 55,511 [55,039–56,178], n=3 | 194,650 [193,446–196,611], n=3 | 3.5× faster |
| Python two tags replay (messages/s) | 216,158 [215,933–216,615], n=3 | 578,001 [568,351–578,348], n=3 | 2.7× faster |
| Python two tags handoff (messages/s) | 53,712 [53,686–54,573], n=3 | 193,460 [188,917–194,312], n=3 | 3.6× faster |
| Node one tag replay (messages/s) | 202,872 [198,758–208,488], n=3 | 203,384 [196,929–205,890], n=3 | 0.3% faster |
| Node one tag handoff (messages/s) | 58,009 [57,349–59,384], n=3 | 84,740 [84,659–86,066], n=3 | 46% faster |
| Node two tags replay (messages/s) | 188,336 [186,511–188,437], n=3 | 165,257 [164,673–182,844], n=3 | 12% slower |
| Node two tags handoff (messages/s) | 56,732 [56,333–56,979], n=3 | 81,021 [80,890–81,588], n=3 | 43% faster |
| Python (asyncio) one tag replay (messages/s) | 219,810 [219,379–221,911], n=3 | 537,252 [536,007–538,486], n=3 | 2.4× faster |
| Python (asyncio) one tag handoff (messages/s) | 55,395 [54,548–55,402], n=3 | 88,312 [86,338–88,518], n=3 | 59% faster |
| Python (asyncio) two tags replay (messages/s) | 215,599 [210,464–218,313], n=3 | 512,996 [510,081–524,452], n=3 | 2.4× faster |
| Python (asyncio) two tags handoff (messages/s) | 54,704 [54,267–54,882], n=3 | 86,691 [85,416–86,898], n=3 | 58% faster |
| C one tag replay (messages/s) | 867,168 [864,497–879,040], n=3 | 1,275,703 [1,145,025–1,277,381], n=3 | 47% faster |
| C one tag handoff (messages/s) | 122,696 [121,965–123,100], n=3 | 355,054 [353,173–356,764], n=3 | 2.9× faster |
| C two tags replay (messages/s) | 836,095 [814,720–844,377], n=3 | 1,191,670 [1,186,393–1,205,691], n=3 | 43% faster |
| C two tags handoff (messages/s) | 120,280 [119,233–121,906], n=3 | 347,173 [346,237–347,481], n=3 | 2.9× faster |
| Go one tag replay (messages/s) | 476,299 [475,914–484,663], n=3 | 494,421 [482,315–511,484], n=3 | 3.8% faster |
| Go one tag handoff (messages/s) | 82,896 [82,777–83,411], n=3 | 189,189 [188,171–189,823], n=3 | 2.3× faster |
| Go two tags replay (messages/s) | 458,804 [443,640–460,925], n=3 | 494,028 [487,986–496,735], n=3 | 7.7% faster |
| Go two tags handoff (messages/s) | 83,031 [82,191–83,909], n=3 | 185,916 [185,817–187,143], n=3 | 2.2× faster |
| CLI tag-filtered delivery p50 (ms) | 2.89 [1.85–4.53], n=3 | 0.641 [0.631–0.752], n=3 | At least 2.5× faster |
| CLI tag-filtered delivery p95 (ms) | 5.11 [2.69–5.79], n=3 | 0.731 [0.691–1.34], n=3 | At least 2× faster |
| CLI tag-filtered wait CPU (% of one core per reader) | 0.4 [0.3–0.4], n=3 | 0 [0–0], n=3 | Too low to measure |
| Python tag-filtered delivery p50 (ms) | 23.9 [11.4–26.4], n=3 | 0.914 [0.895–1], n=3 | At least 11× faster |
| Python tag-filtered delivery p95 (ms) | 43.1 [32.5–43.3], n=3 | 1.06 [0.969–1.07], n=3 | 41× faster |
| Python tag-filtered wait CPU (% of one core per reader) | 0.2 [0.199–0.299], n=3 | 0.1 [0.1–0.1], n=3 | 50% less CPU |
| Node tag-filtered delivery p50 (ms) | 27.3 [27–27.3], n=3 | 1.43 [1.32–1.49], n=3 | 19× faster |
| Node tag-filtered delivery p95 (ms) | 41.8 [37.1–47.1], n=3 | 1.58 [1.39–1.59], n=3 | 27× faster |
| Node tag-filtered wait CPU (% of one core per reader) | 0.399 [0.299–0.498], n=3 | 0.1 [0–0.1], n=3 | 75% less CPU |
| CLI fetch last 20 matches (ms) | 1.27 [1.26–1.29], n=3 | 0.693 [0.693–0.784], n=3 | 45% less time |

### Large text

| Measure | 1.3.0 | 2.0.1 | Change |
| --- | --- | --- | --- |
| CLI 256 KiB text replay (messages/s) | 2,030 [2,008–2,070], n=3 | 2,319 [2,230–2,414], n=3 | 14% faster |
| CLI 256 KiB text handoff (messages/s) | 250 [246–251], n=3 | 574 [574–576], n=3 | 2.3× faster |
| Rust 256 KiB text replay (messages/s) | 5,769 [5,635–5,866], n=3 | 10,139 [9,818–10,291], n=3 | 76% faster |
| Rust 256 KiB text handoff (messages/s) | 2,622 [2,612–2,622], n=3 | 1,918 [1,903–1,919], n=3 | 27% slower |
| Python 256 KiB text replay (messages/s) | 2,170 [2,159–2,174], n=3 | 7,028 [6,917–7,029], n=3 | 3.2× faster |
| Python 256 KiB text handoff (messages/s) | 727 [726–729], n=3 | 2,391 [2,370–2,406], n=3 | 3.3× faster |
| Node 256 KiB text replay (messages/s) | 1,656 [1,627–1,664], n=3 | 2,905 [2,848–2,955], n=3 | 75% faster |
| Node 256 KiB text handoff (messages/s) | 497 [493–501], n=3 | 984 [979–988], n=3 | 98% faster |
| Python (asyncio) 256 KiB text replay (messages/s) | 2,152 [2,147–2,174], n=3 | 5,178 [4,987–5,202], n=3 | 2.4× faster |
| Python (asyncio) 256 KiB text handoff (messages/s) | 723 [719–724], n=3 | 1,757 [1,756–1,759], n=3 | 2.4× faster |
| C 256 KiB text replay (messages/s) | 3,298 [3,291–3,330], n=3 | 5,034 [3,674–5,065], n=3 | 53% faster |
| C 256 KiB text handoff (messages/s) | 1,354 [1,347–1,356], n=3 | 2,481 [2,474–2,511], n=3 | 83% faster |
| Go 256 KiB text replay (messages/s) | 1,907 [1,871–1,950], n=3 | 1,790 [1,781–1,794], n=3 | 6.1% slower |
| Go 256 KiB text handoff (messages/s) | 618 [615–621], n=3 | 1,225 [1,224–1,234], n=3 | 98% faster |
| CLI 256 KiB text delivery p50 (ms) | 10.9 [10.5–11.8], n=3 | 6.03 [5.82–6.19], n=3 | 44% less time |
| CLI 256 KiB text delivery p95 (ms) | 13.8 [13.4–13.9], n=3 | 6.63 [6.59–7.02], n=3 | 2.1× faster |
| CLI 256 KiB text wait CPU (% of one core per reader) | 0.831 [0.665–0.831], n=3 | 0.166 [0.166–0.166], n=3 | 80% less CPU |
| 256 KiB text in an 8 MiB pool (messages retained) | 29 [29–29], n=1 | 30 [30–30], n=1 | 1.03× as many |

Restore `release-scorecard-2.0.1/debian-arm64` and `release-scorecard-2.0.1/startup-debian-arm64` for the checked samples.

## Windows ARM64 VM

Windows 11 ARM64 VMware Fusion VM, build 26300, 3 vCPUs, 7 GiB, NTFS.

### Headline numbers

| Measure | 1.3.0 | 2.0.1 | Change |
| --- | --- | --- | --- |
| Rust peak sustained feed and follow (messages/s) | 16,157 [15,934–16,167], n=3 | 458,559 [444,441–465,852], n=3 | 28× faster |
| CLI peak sustained pipe feed and follow (messages/s) | 12,546 [12,441–12,592], n=3 | 127,167 [124,387–127,304], n=3 | 10× faster |
| Waiting reader p50 (ms) | 24.3 [22.4–27], n=3 | 1.29 [1.26–1.32], n=3 | 19× faster |
| Waiting reader p95 (ms) | 50.2 [47.7–50.9], n=3 | 21.5 [1.67–22.8], n=3 | At least 2.1× faster |
| CLI feed process p50 (ms) | 15.9 [15.5–15.9], n=3 | 15.6 [15.5–15.9], n=3 | 1.9% less time |
| uvx cold start p50 (ms) | 1.3.0 only published an x64 Windows package | 1,382 [1,363–1,483], n=3 | — |
| npx cold start p50 (ms) | 1.3.0 only published an x64 Windows package | 3,988 [3,287–13,036], n=3 | — |
| MCP stdio feed call p50 (ms) | 0.184 [0.18–0.186], n=3 | 0.202 [0.2–0.206], n=3 | 9.8% longer |
| MCP HTTPS feed call p50 (ms) | 0.473 [0.473–0.487], n=3 | 0.419 [0.346–0.433], n=3 | 11% less time |
| Quiet CLI reader, 16 waiting (% of one core per reader) | 0.0195 [0–0.0391], n=3 | 0 [0–0.00976], n=3 | Too low to measure |
| small JSON in a 1 MiB pool (messages retained) | 1,826 [1,826–1,826], n=1 | 3,173 [3,173–3,173], n=1 | 1.74× as many |
| agent handoff in a 1 MiB pool (messages retained) | 1,223 [1,223–1,223], n=1 | 1,763 [1,763–1,763], n=1 | 1.44× as many |

### Small messages, logs, startup and quiet readers

| Measure | 1.3.0 | 2.0.1 | Change |
| --- | --- | --- | --- |
| Rust one message at a time (messages/s) | 16,157 [15,934–16,167], n=3 | 13,308 [13,136–13,375], n=3 | 18% slower |
| Retained CI logs, local (s) | 0.821 [0.772–0.862], n=3 | 0.736 [0.726–1.07], n=3 | Unsettled |
| Retained CI logs, HTTPS (s) | 1.3.0 returned no HTTPS record within the 30-second read deadline | 1.55 [1.51–1.57], n=3 | — |
| 192 KiB PNG in a 64 MiB pool (messages retained) | 334 [334–334], n=1 | 251 [251–251], n=1 | 25% fewer |
| Rust 16 KiB text replay (messages/s) | 39,511 [39,203–41,805], n=3 | 15,177 [13,269–36,700], n=3 | Unsettled |
| Python small JSON handoff (messages/s) | 13,084 [13,080–13,137], n=3 | 20,913 [20,724–21,343], n=3 | 60% faster |
| Python small JSON feed call (calls/s) | 15,377 [15,371–15,440], n=3 | 28,646 [28,310–29,406], n=3 | 86% faster |
| Python small JSON read call (calls/s) | 90,347 [88,473–93,353], n=3 | 87,015 [86,984–87,894], n=3 | 3.7% slower |
| Node small JSON replay (messages/s) | 1.3.0 only published an x64 Windows package | 184,207 [183,285–184,675], n=3 | — |
| Node small JSON feed call (calls/s) | — | 26,974 [26,226–27,154], n=3 | — |
| Node small JSON read call (calls/s) | — | 93,445 [90,441–94,286], n=3 | — |
| Go small JSON replay (messages/s) | The Windows Go cgo binding has no supported SDK integration | The Windows Go cgo binding has no supported SDK integration | — |
| uvx warm start p50 (ms) | 1.3.0 only published an x64 Windows package | 286 [267–299], n=3 | — |
| npx warm start p50 (ms) | 1.3.0 only published an x64 Windows package | 732 [712–757], n=3 | — |
| Quiet CLI reader, 1 waiting (% of one core per reader) | 0 [0–0], n=3 | 0 [0–0], n=3 | — |
| Quiet Python reader, 1 waiting (% of one core per reader) | 0 [0–0], n=3 | 0 [0–0], n=3 | — |
| Quiet Python reader, 16 waiting (% of one core per reader) | 0 [0–0], n=3 | 0 [0–0], n=3 | — |
| Quiet Node reader, 1 waiting (% of one core per reader) | 1.3.0 only published an x64 Windows package | 0.312 [0–0.312], n=3 | — |
| Quiet Node reader, 16 waiting (% of one core per reader) | 1.3.0 only published an x64 Windows package | 0.195 [0.107–0.351], n=3 | — |

### Tagged messages

| Measure | 1.3.0 | 2.0.1 | Change |
| --- | --- | --- | --- |
| CLI one tag replay (messages/s) | 71,092 [70,584–72,624], n=3 | 324,317 [319,360–328,935], n=3 | 4.6× faster |
| CLI one tag handoff (messages/s) | 568 [548–579], n=3 | 6,687 [6,647–6,693], n=3 | 12× faster |
| CLI two tags replay (messages/s) | 68,335 [67,057–68,547], n=3 | 308,458 [296,528–316,622], n=3 | 4.5× faster |
| CLI two tags handoff (messages/s) | 575 [568–582], n=3 | 6,641 [6,639–6,741], n=3 | 12× faster |
| Rust one tag replay (messages/s) | 186,192 [167,637–190,216], n=3 | 526,401 [526,400–532,665], n=3 | 2.8× faster |
| Rust one tag handoff (messages/s) | 16,710 [16,593–16,882], n=3 | 22,493 [22,325–22,494], n=3 | 35% faster |
| Rust two tags replay (messages/s) | 188,704 [187,373–192,582], n=3 | 507,239 [505,814–513,326], n=3 | 2.7× faster |
| Rust two tags handoff (messages/s) | 16,686 [16,555–16,891], n=3 | 22,644 [22,473–22,691], n=3 | 36% faster |
| Python one tag replay (messages/s) | 97,624 [97,010–99,896], n=3 | 332,311 [327,334–337,899], n=3 | 3.4× faster |
| Python one tag handoff (messages/s) | 13,051 [13,013–13,253], n=3 | 20,898 [20,633–20,916], n=3 | 60% faster |
| Python two tags replay (messages/s) | 98,204 [98,077–98,365], n=3 | 318,963 [316,503–319,491], n=3 | 3.2× faster |
| Python two tags handoff (messages/s) | 12,975 [12,975–13,342], n=3 | 20,789 [20,733–20,875], n=3 | 60% faster |
| Node one tag replay (messages/s) | 1.3.0 only published an x64 Windows package | 113,960 [112,154–116,161], n=3 | — |
| Node one tag handoff (messages/s) | 1.3.0 only published an x64 Windows package | 18,295 [18,263–18,431], n=3 | — |
| Node two tags replay (messages/s) | 1.3.0 only published an x64 Windows package | 102,463 [101,769–105,056], n=3 | — |
| Node two tags handoff (messages/s) | 1.3.0 only published an x64 Windows package | 18,084 [17,941–18,105], n=3 | — |
| Python (asyncio) one tag replay (messages/s) | 100,288 [99,650–100,916], n=3 | 324,755 [317,261–329,483], n=3 | 3.2× faster |
| Python (asyncio) one tag handoff (messages/s) | 13,078 [13,071–13,236], n=3 | 12,748 [12,718–13,247], n=3 | 2.5% slower |
| Python (asyncio) two tags replay (messages/s) | 98,024 [95,857–98,540], n=3 | 315,398 [311,115–316,653], n=3 | 3.2× faster |
| Python (asyncio) two tags handoff (messages/s) | 13,275 [12,967–13,325], n=3 | 12,941 [12,751–12,941], n=3 | 2.5% slower |
| C one tag replay (messages/s) | 185,011 [180,981–189,112], n=3 | 582,698 [568,542–585,325], n=3 | 3.1× faster |
| C one tag handoff (messages/s) | 14,837 [14,607–14,866], n=3 | 20,509 [20,036–21,495], n=3 | 38% faster |
| C two tags replay (messages/s) | 166,957 [156,019–173,112], n=3 | 516,231 [499,964–523,883], n=3 | 3.1× faster |
| C two tags handoff (messages/s) | 13,909 [13,677–14,334], n=3 | 19,714 [19,285–20,143], n=3 | 42% faster |
| Go one tag replay (messages/s) | The Windows Go cgo binding has no supported SDK integration | The Windows Go cgo binding has no supported SDK integration | — |
| Go one tag handoff (messages/s) | The Windows Go cgo binding has no supported SDK integration | The Windows Go cgo binding has no supported SDK integration | — |
| Go two tags replay (messages/s) | The Windows Go cgo binding has no supported SDK integration | The Windows Go cgo binding has no supported SDK integration | — |
| Go two tags handoff (messages/s) | The Windows Go cgo binding has no supported SDK integration | The Windows Go cgo binding has no supported SDK integration | — |
| Node tag-filtered delivery p50 (ms) | 1.3.0 only published an x64 Windows package | 3.46 [2.97–3.57], n=3 | — |
| Node tag-filtered delivery p95 (ms) | 1.3.0 only published an x64 Windows package | 4.09 [3.88–8.31], n=3 | — |
| CLI tag-filtered delivery p50 (ms) | 18.4 [7.23–27], n=3 | 1.67 [1.59–2.41], n=3 | At least 3× faster |
| CLI tag-filtered delivery p95 (ms) | 31.9 [29.7–35.9], n=3 | 2.64 [1.95–2.81], n=3 | 12× faster |
| CLI tag-filtered wait CPU (% of one core per reader) | 0.311 [0.311–0.312], n=3 | 0.156 [0.156–0.469], n=3 | 50% less CPU |
| Python tag-filtered delivery p50 (ms) | 28.4 [20.1–30.8], n=3 | 2.09 [2.01–2.29], n=3 | At least 8.7× faster |
| Python tag-filtered delivery p95 (ms) | 41.5 [32.9–42.5], n=3 | 2.58 [2.09–2.8], n=3 | 16× faster |
| Python tag-filtered wait CPU (% of one core per reader) | 0 [0–0], n=3 | 0 [0–0], n=3 | — |
| CLI fetch last 20 matches (ms) | 22.4 [21.8–22.5], n=3 | 18 [18–18.3], n=3 | 20% less time |
| Node tag-filtered wait CPU (% of one core per reader) | — | 0.625 [0.156–0.781], n=3 | — |

### Large text

| Measure | 1.3.0 | 2.0.1 | Change |
| --- | --- | --- | --- |
| CLI 256 KiB text replay (messages/s) | 429 [423–440], n=3 | 802 [801–840], n=3 | 87% faster |
| CLI 256 KiB text handoff (messages/s) | 95 [94.6–95.4], n=3 | 234 [234–235], n=3 | 2.5× faster |
| Rust 256 KiB text replay (messages/s) | 3,021 [2,987–3,073], n=3 | 3,909 [3,879–3,922], n=3 | 29% faster |
| Rust 256 KiB text handoff (messages/s) | 1,420 [1,238–1,423], n=3 | 1,300 [1,279–1,302], n=3 | 8.5% slower |
| Python 256 KiB text replay (messages/s) | 299 [299–478], n=3 | 1,114 [1,097–1,139], n=3 | At least 2.3× faster |
| Python 256 KiB text handoff (messages/s) | 359 [124–399], n=3 | 1,095 [1,043–1,102], n=3 | At least 2.6× faster |
| Node 256 KiB text replay (messages/s) | 1.3.0 only published an x64 Windows package | 873 [825–882], n=3 | — |
| Node 256 KiB text handoff (messages/s) | 1.3.0 only published an x64 Windows package | 489 [474–507], n=3 | — |
| Python (asyncio) 256 KiB text replay (messages/s) | 578 [286–597], n=3 | 1,043 [951–1,058], n=3 | At least 59% faster |
| Python (asyncio) 256 KiB text handoff (messages/s) | 344 [220–363], n=3 | 863 [859–912], n=3 | At least 2.4× faster |
| C 256 KiB text replay (messages/s) | 1,873 [1,393–1,896], n=3 | 2,748 [2,743–2,763], n=3 | 47% faster |
| C 256 KiB text handoff (messages/s) | 850 [846–856], n=3 | 1,342 [1,320–1,342], n=3 | 58% faster |
| Go 256 KiB text replay (messages/s) | The Windows Go cgo binding has no supported SDK integration | The Windows Go cgo binding has no supported SDK integration | — |
| Go 256 KiB text handoff (messages/s) | The Windows Go cgo binding has no supported SDK integration | The Windows Go cgo binding has no supported SDK integration | — |
| CLI 256 KiB text delivery p50 (ms) | 45.5 [41.3–46.9], n=3 | 14.2 [13.8–14.6], n=3 | 3.2× faster |
| CLI 256 KiB text delivery p95 (ms) | 66.6 [64.1–71.2], n=3 | 21.4 [20.6–22.4], n=3 | 3.1× faster |
| CLI 256 KiB text wait CPU (% of one core per reader) | 2.84 [2.32–3.1], n=3 | 1.3 [0.26–1.56], n=3 | 54% less CPU |
| 256 KiB text in an 8 MiB pool (messages retained) | 29 [29–29], n=1 | 30 [30–30], n=1 | 1.03× as many |

Restore `release-scorecard-2.0.1/windows-arm64` and `release-scorecard-2.0.1/startup-windows-arm64` for the checked samples.

### Single-reader latency recheck

Eight matched rounds on December 3 confirmed the spread in 2.0.1's p95. Every scheduled message committed and every reader verified it. The builds alternated in pairs, so four 2.0.1 rounds ran right after a 1.3.0 round and four ran right after another 2.0.1 round.

The slow rounds depend on run order. Every 2.0.1 round that followed a 1.3.0 round was slow, and every 2.0.1 round that followed another 2.0.1 round was fast:

| 2.0.1 round ran after | Rounds | p95 per round |
| --- | ---: | --- |
| A 1.3.0 round | 4 | 18.0–22.0 ms |
| A 2.0.1 round | 4 | 1.36–2.05 ms |

In the slow rounds, a delay of 16–25 ms hit about every seventh message, roughly every 1.4 seconds, for the whole round. p95 from feed start to the writer's receipt took 18.0–22.3 ms, and the reader finished its check within 0.53 ms of the receipt at p95 in every round. The 1.3.0 rounds took 47–51 ms whichever build ran before them. Something the 1.3.0 round leaves running for several seconds may delay the next writer. The traces don't show what it is.

| Measure | 1.3.0 | 2.0.1 | Change |
| --- | --- | --- | --- |
| Waiting reader p50 (ms) | 26.2 [22.3–27.8], n=8 | 1.12 [0.769–1.36], n=8 | At least 16× faster |
| Waiting reader p95 (ms) | 48.8 [47.4–50.8], n=8 | 10 [1.36–22], n=8 | At least 2.2× faster |

Restore `release-scorecard-2.0.1/windows-latency-recheck` for the new samples.

[After the release, a smaller benchmark pool removed the run-order effect.](scorecard-2.0.1-follow-up.md#waiting-on-the-windows-arm64-vm)

## Capped Debian ARM64 VM

Debian 13 ARM64 VMware Fusion VM, ext4, Plasmite on 25% of guest CPU 2 with 512 MiB, verifier on guest CPU 3.

### Cold package startup and MCP calls

| Measure | 1.3.0 | 2.0.1 | Change |
| --- | --- | --- | --- |
| uvx cold start p50 (ms) | 1.3.0 PyPI has no Linux ARM64 wheel | 1,409 [1,308–1,678], n=3 | — |
| npx cold start p50 (ms) | 1.3.0 npm has no Linux ARM64 CLI | 5,096 [4,597–6,606], n=3 | — |
| MCP HTTPS feed call p50 (ms) | 0.185 [0.129–0.194], n=3 | 0.129 [0.111–0.135], n=3 | Unsettled |

### Log catch-up and warm package startup

| Measure | 1.3.0 | 2.0.1 | Change |
| --- | --- | --- | --- |
| Retained CI logs, local (s) | 1.29 [1.16–1.31], n=3 | 0.429 [0.414–0.434], n=3 | 3× faster |
| Verifier CPU time, local (ms) | 431 [389–434], n=3 | 357 [352–358], n=3 | 17% less time |
| Server and reader CPU time, local (ms) | 310 [290–320], n=3 | 90 [90–100], n=3 | 3.4× faster |
| Retained CI logs, HTTPS (s) | 9.01 [8.49–9.67], n=3 | 1.89 [1.88–1.9], n=3 | 4.8× faster |
| Verifier CPU time, HTTPS (ms) | 625 [608–643], n=3 | 469 [469–470], n=3 | 25% less time |
| Server and reader CPU time, HTTPS (ms) | 2,220 [2,070–2,380], n=3 | 450 [450–460], n=3 | 4.9× faster |
| uvx warm start p50 (ms) | 1.3.0 PyPI has no Linux ARM64 wheel | 182 [107–183], n=3 | — |
| npx warm start p50 (ms) | 1.3.0 npm has no Linux ARM64 CLI | 1000 [898–1,103], n=3 | — |

The verifier checked every record on a separate guest CPU, outside the Plasmite quota. The tables separate its CPU time from the server and reader process CPU time. The scope allowed 512 MiB and completed without an out-of-memory kill.

Restore `release-scorecard-2.0.1/debian-capped` and `release-scorecard-2.0.1/startup-debian-capped` for the checked samples.

## Release claims

Use the [metric definitions](scorecard.md#release-claims) to match each claim to its workload. The CLI pipe and Rust peak gains span 6.7–28× across these hosts.

### Mac claims

| Measure | 1.3.0 → 2.0.1 |
| --- | --- |
| CLI peak sustained pipe feed and follow (messages/s) | 65,427 → 915,229 (14× faster) |
| Rust peak sustained feed and follow (messages/s) | 90,864 → 692,137 (7.6× faster) |
| Rust small JSON replay (messages/s) | 904,162 → 1,113,091 (23% faster) |
| Rust small JSON handoff (messages/s) | 82,859 → 229,388 (2.8× faster) |
| Python small JSON handoff (messages/s) | 47,829 → 159,346 (3.3× faster) |
| Node small JSON handoff (messages/s) | 48,110 → 100,721 (2.1× faster) |
| C small JSON replay (messages/s) | 771,860 → 1,280,293 (66% faster) |
| C small JSON handoff (messages/s) | 79,547 → 264,340 (3.3× faster) |
| Go small JSON handoff (messages/s) | 63,552 → 158,982 (2.5× faster) |
| Feed to last reader p50 (ms) | 54.4 → 0.759 (72× faster) |
| Quiet CLI reader, 16 waiting (% of one core per reader) | 0.0497 → 0.0035 (93% less CPU) |
| small JSON in a 1 MiB pool (messages retained) | 1,826 → 3,173 (1.74× as many) |
| 192 KiB PNG in a 64 MiB pool (messages retained) | 334 → 251 (25% fewer) |
| CLI tag-filtered delivery p50 (ms) | 41.2 → 0.569 (72× faster) |
| Python tag-filtered delivery p50 (ms) | 35.9 → 0.71 (51× faster) |
| CLI 256 KiB text delivery p50 (ms) | 31.2 → 5.02 (6.2× faster) |

### Debian ARM64 VM claims

| Measure | 1.3.0 → 2.0.1 |
| --- | --- |
| CLI peak sustained pipe feed and follow (messages/s) | 84,605 → 564,008 (6.7× faster) |
| Rust peak sustained feed and follow (messages/s) | 114,733 → 859,979 (7.5× faster) |
| Rust small JSON replay (messages/s) | 1,230,583 → 1,269,183 (3.1% faster) |
| Rust small JSON handoff (messages/s) | 177,514 → 323,449 (82% faster) |
| Python small JSON handoff (messages/s) | 56,824 → 201,826 (3.6× faster) |
| Node small JSON handoff (messages/s) | 61,564 → 107,104 (74% faster) |
| C small JSON replay (messages/s) | 934,325 → 1,444,230 (55% faster) |
| C small JSON handoff (messages/s) | 118,283 → 360,426 (3× faster) |
| Go small JSON handoff (messages/s) | 86,323 → 194,453 (2.3× faster) |
| Feed to last reader p50 (ms) | 47.1 → 0.719 (65× faster) |
| Quiet CLI reader, 16 waiting (% of one core per reader) | 0.15 → 0 (too low to measure) |
| small JSON in a 1 MiB pool (messages retained) | 1,826 → 3,173 (1.74× as many) |
| 192 KiB PNG in a 64 MiB pool (messages retained) | 334 → 251 (25% fewer) |
| CLI tag-filtered delivery p50 (ms) | 2.89 → 0.641 (at least 2.5× faster) |
| Python tag-filtered delivery p50 (ms) | 23.9 → 0.914 (at least 11× faster) |
| CLI 256 KiB text delivery p50 (ms) | 10.9 → 6.03 (44% less time) |

### Windows ARM64 VM claims

| Measure | 1.3.0 → 2.0.1 |
| --- | --- |
| CLI peak sustained pipe feed and follow (messages/s) | 12,546 → 127,167 (10× faster) |
| Rust peak sustained feed and follow (messages/s) | 16,157 → 458,559 (28× faster) |
| Rust small JSON replay (messages/s) | 174,907 → 502,461 (2.9× faster) |
| Rust small JSON handoff (messages/s) | 14,666 → 20,757 (42% faster) |
| Python small JSON handoff (messages/s) | 13,084 → 20,913 (60% faster) |
| C small JSON replay (messages/s) | 190,988 → 623,092 (3.3× faster) |
| C small JSON handoff (messages/s) | 16,580 → 23,164 (40% faster) |
| Feed to last reader p50 (ms) | 43.9 → 3.03 (14× faster) |
| Quiet CLI reader, 16 waiting (% of one core per reader) | 0.0195 → 0 (too low to measure) |
| small JSON in a 1 MiB pool (messages retained) | 1,826 → 3,173 (1.74× as many) |
| 192 KiB PNG in a 64 MiB pool (messages retained) | 334 → 251 (25% fewer) |
| CLI tag-filtered delivery p50 (ms) | 18.4 → 1.67 (at least 3× faster) |
| Python tag-filtered delivery p50 (ms) | 28.4 → 2.09 (at least 8.7× faster) |
| CLI 256 KiB text delivery p50 (ms) | 45.5 → 14.2 (3.2× faster) |
