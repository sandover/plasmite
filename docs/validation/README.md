# Validation reports

These reports record checks against particular builds and machines on particular dates. Each describes what was observed and what the check does not establish. Current setup instructions live in the [cookbook](../cookbook.md), the [serving guide](../record/serving.md) and [distribution](../record/distribution.md).

Repeat a check before applying its result to a different version or host.

- [Platform conventions audit](platform-conventions-2026-11-23.md) covers data paths, installed services, completions and terminal behavior (November 2026, 2.0 draft).
- [MCP client connections](mcp-clients.md): Claude Code and Codex connecting over stdio and HTTPS with default settings (November 2026, `2.0.0-dev`).
- [MCP resource notifications and agent wake-up](mcp-wake-up.md): resource notification experiments, native OpenCode wake-up with MCP Events, and the client compatibility findings (November 2026, `2.0.0-dev`).
- [Windows and Mac services](windows-boot-validation.md): native Windows service startup before sign-in, updates and rollback, and a macOS LaunchDaemon trial (October 2026, `1.1.0-dev`).
- [Plaintext pool recovery](plaintext-recovery.md) covers independent extraction, killed writers, and interrupted disk snapshots.
- [Debian VM services](debian-vm-validation.md): startup before login, reboot recovery, connection failures and retained sensor history (November 2026, `1.3.0-dev`).

## Recording a check

Automated tests cannot show that a server starts before anyone logs in, or that an archive works on physical hardware. Record those claims here as dated reports.

For an installed server, on each host:

1. Install as the account that owns the pool and access keys; on Windows, approve the User Account Control prompt with that account. Check `plasmite serve status --all`, the public URL, the listener and a client request.
2. On a host whose storage mounts without sign-in, reboot and leave the owner signed out. From another machine, read a pool over HTTPS through a saved connection. If a disk needs a person to unlock it, test recovery after the unlock and record that narrower result.
3. Sign in as the owner. Check `plasmite serve status --all` and `plasmite serve logs`, then run `stop`, `start`, and `restart` for that directory. Before uninstalling, save the service ID and the `setup.program` path from `plasmite serve status --all --format json`. The last directory in that path names the service ID.
4. Run `serve uninstall` for that directory. Confirm that `serve status --all` no longer lists it and that its installation directory contains no executable or saved setup. Confirm the native registration is gone with `systemctl cat SERVICE_ID.service` on Linux, `sudo launchctl print system/SERVICE_ID` on macOS, or `sc.exe query SERVICE_ID` on Windows. On Linux and macOS, check that the matching unit or plist file is gone from `/etc/systemd/system` or `/Library/LaunchDaemons`. Read the retained pool and confirm the keys and certificate files still exist.

For a Raspberry Pi, record the model, OS and architecture, archive version, the commands run and the pool sizes exercised. Hosted CI, a service restart and a physical reboot establish different facts, so name which one each result comes from.

The [Pi 2 measurements](../performance/raspberry-pi-2.md) cover the ARMv7 preview on a running 32-bit board.

No physical Linux or Raspberry Pi boot check has passed yet. A Debian VM result covers its tested software and environment, not a physical Pi or recovery from power loss.

## VMware Fusion runs

Check Fusion's running list first. If the target VM already runs, connect through its configured SSH helper and leave its existing session in place. If it is off, start it once from Fusion and verify guest readiness over SSH. Record the guest identity, boot ID, and artifact or source revision before starting the check. Use a separate scratch directory for builds and pools.

When a run owns the VM's power state, shut down through the guest or Fusion's graceful shutdown action. Confirm the guest leaves the running list and its current log records a clean shutdown. If the VM disappears unexpectedly or Fusion reports that its virtual disk needs repair, inspect the VM log before another startup. Preserve the original disk and test recovery on a separate copy. A copy using the original virtual network identity can run only while the original is off. Other healthy guests can continue their work.
