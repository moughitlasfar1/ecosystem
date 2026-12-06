# Ecosystem Real-Device Verification Matrix

Run this checklist before tagging any release across **1 Linux PC Hub**, **2 Android Phones**, and **1 Android TV**.

| Area | Test Case | Expected Result | PC | Phone A | Phone B | TV |
|---|---|---|---|---|---|---|
| **Pairing & Trust** | QR pair with 6-digit PIN + SAC approval | Peer appears in Security tab; `files=ask`, `screen/camera/mic/audio/storage/quick_actions=false` | [ ] | [ ] | [ ] | [ ] |
| **Permission Model v2** | Phone requests `screen_out` while `screen=false` & Sidecar idle | PC rejects with `E_FORBIDDEN (permission_denied:screen)` | [ ] | [ ] | [ ] | [ ] |
| **Portal Refusal** | Start Sidecar on PC -> click **Cancel** on KDE ScreenCast dialog | Sidecar stops cleanly (`declined`), does **not** fall back to `spectacle` | [ ] | — | — | — |
| **AirDrop Drop** | Drag file from Dolphin onto PC Hub -> Send to Phone; Share file from Phone -> PC | Encrypted `files.v2` completes with SHA-256 match + KDE toast | [ ] | [ ] | [ ] | [ ] |
| **Universal Clipboard** | Copy text & screenshot on PC -> paste on Phone; copy photo on Phone -> paste on PC | Syncs once with zero echo loop | [ ] | [ ] | [ ] | — |
| **Continuity Camera** | Start Phone Webcam -> verify upright video in PC preview & `/dev/video10` in OBS/Browser; Flip Lens | Upright video, front lens mirrored, clean stop | [ ] | [ ] | — | — |
| **Continuity Mic** | Start Phone Mic -> verify `Ecosystem_Mic` input in PipeWire/OBS | Clear 48 kHz mono audio, clean teardown | [ ] | [ ] | — | — |
| **PipeWire Audio Sink** | Start Audio Sink -> select `Ecosystem_Audio` on PC -> play audio | Plays low-latency on Phone or TV | [ ] | [ ] | — | [ ] |
| **Sidecar 60 fps** | Start Sidecar -> approve portal -> open Sidecar on Phone -> 2-finger scroll + long-press | Smooth stream, scroll & right-click work | [ ] | [ ] | — | — |
| **Universal Control** | Click Start Cursor -> move across pad -> click, drag-swipe, right-click, wheel, type, Esc | System-wide coral cursor glides over all apps; persistent notification shown; hides on Esc & disconnect | [ ] | [ ] | — | [ ] |
| **Storage Browser & Quick Actions** | Browse Camera/Downloads -> Pull file; tap Torch / DND / Vol / Find My Phone | File pulls over AEAD `files.v2`; actions trigger immediately; Ring sounds in Silent mode | [ ] | [ ] | — | [ ] |
| **Encrypted TV Cast** | Cast local video from PC -> Android TV | TV player shows lock badge (`Encrypted AEAD Cast`) | [ ] | — | — | [ ] |
| **Ecosystem Doctor** | Security -> Run Health Check | Reports accurate status for all 9 checks with copyable fixes | [ ] | — | — | — |
