# Evaluate the optional plaintext pool for 2.0

Ergo epic **B7HJBU** tracks the opt-in pool. It supersedes the earlier
hard-cutover epic **EJKH47**. The text branch is the evaluation branch.

| Task | Outcome |
| --- | --- |
| W5BHJ6 | Specify the guide, editable description, value model, version rules, and sequence recovery |
| 7PBBEN | Implement the plaintext file and normal local pool operations |
| NT5GTA | Keep all five language bindings coherent and optimize the selected-field paths |
| VGEZLL | Check standalone recovery, sequence identity, and matched workload costs |

Keep the normal API and transports common to both pool formats. Expose the
storage choice when creating a pool. Test the same writer-to-reader jobs
against the binary and plaintext implementations. Record throughput,
delivery, retention, and memory alongside the behavior that each workload
exercises. Keep the branch separate while deciding whether to ship it.
