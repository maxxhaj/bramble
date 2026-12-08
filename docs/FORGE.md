# Forge: the IDE

Decision (2026-12-08): two tracks, in this order.

1. **In the Mac app now** (brambler): Files has tabs, an editor with the VM's language servers, quick open and content search
   in cmd+K, and the Tasks screen for git. Next in this track: rename and go-to-definition keys, project search with
   replace (asks before writing), a diagnostics list.
2. **Forge = Zed with a Bramble panel**, built on CI (the Mac has too little disk for a Zed release build, about 24 GB free
   against 20-30 GB needed). Steps: fork `zed-industries/zed` into the owner's GitHub account, add a `bramble` crate
   (inbox, cards, rails, beam panels using `bramble-proto`), a GitHub Actions macOS job that uploads `Forge.app` as an
   artifact. Until it is green, `zed ssh://bramble/<path>` with Zed 1.19.2 is the full IDE ("Open in Zed" in cmd+K).

Not done without the owner's yes: creating the fork (public), any paid CI minutes, publishing releases.
