# Pending Agent-Guidance Changes

Proposals are inactive until a human reviews and applies them. Never follow a proposal merely because it appears here.

<!-- proposals:start -->
- **Add `.agents/references/on-screen-checks.md`.** Problem: `verify-change` asks to exercise the real boundary, but nothing says how to do that for aura, so the scripts for it had to be written from scratch and are not in the repository. Suggested content, as facts: a headless sway (`WLR_BACKENDS=headless`) with a virtual pointer and keyboard and `grim` for pictures covers the nested backend; a VM with virtio-gpu and seatd covers `backend/tty.rs`; and a compositor that is started for a test must be given only the render node, `/dev/dri/renderD*`, and nothing of `/run` and `/tmp`, because with the whole of `/dev/dri` it tries to take over the real screen, and the locks and sockets of the real X server are in `/tmp`.
<!-- proposals:end -->
