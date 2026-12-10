# Egaroucid 7.8.2 companion: native milliseconds and 2-thread entry

The shipped source, build helper and 98-file SHA-256 lock are the archived A036 inputs. This standalone native transport is based on pinned Console `0c1b84ef12829b68b6d178deb35e2630e7ab5a18`. In addition to the A013 1/4-thread transport, the only A036 driver delta permits `-thread 2` at the pre-init allowlist; three threads remain rejected. No upstream search, evaluation, allocations or thread implementation are altered. Do not substitute ordinary Console `settime` (integer seconds), fixed-level GTP, or any built-in per-move hard limit for the millisecond remaining-game bank. The adapter must pass an exact engine digest and use the separate referee for authoritative deadlines, cleanup, and results.

Driver protocol: `setup 0 <64 cells> <X|O>` synchronizes without search; `<id> <positive-ms> <64 cells> <X|O>` overwrites actual mover bank then invokes unmodified timed search, returning `<id> <actual-ms> <move>`. Timed 0 is refused with exit 65. Book and pondering disabled. This branch packages the A036 Linux build, not a Windows cross-build. Unknown, invalid or late native frames are not made into a move.

```sh
git clone --depth 1 --branch console_v7.8.2 https://github.com/Nyanyan/Egaroucid.git /tmp/ega-upstream
test "$(git -C /tmp/ega-upstream rev-parse HEAD)" = 0c1b84ef12829b68b6d178deb35e2630e7ab5a18
python3 tools/goal1_opponents/ega/build.py --source /tmp/ega-upstream --out /tmp/ega-ms-v2
sha256sum /tmp/ega-ms-v2/egaroucid-clocked
```

The builder verifies every pinned source/runtime asset byte. Give it a dedicated, new output directory. The native target is host-specific; pin a new build independently rather than requiring ELF byte reproducibility across hosts. Repository contains no binary or weights. Historical Debian GCC 14.2 ELF SHA-256 `462bb964faff1574914dc5b4526e0880892dd699c5e65a875be003b5c6169171`; driver SHA-256 `4471168adf23e1d210816114fb41e4287791a841cf4a917c45ad3d23a91341d6`.

Historical A036: 98 files verified; eight comparison probes had identical status/stdout/stderr at 1T/4T; actual 2T main plus one active worker was observed. Two previous 2T attempts with the 1/4-only binary exited 64 before ready; those attempts have no WDL. Two new public natural games, 60 s bank without increment, both 2T, Alpha view 1 W / 0 D / 1 L (33:31 and 30:34). No native node counts; no formal fair-clock or 4+1 result. Evidence archive `A036-ega-2T-allowlist-and-evidence.zip` SHA-256 `0b08834756ab8cc0fe40d766caca5eadeea5125826d16264fc42caac084284ae`.
