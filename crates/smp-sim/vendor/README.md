# Vendored physics

`SHA256SUMS` lists each file's hash, and `tests/vendor_manifest.rs` checks it.

## fsmp

- Upstream: https://github.com/DaymareOn/hdtSMP64 (Faster HDT-SMP), commit `30e8653` (4.2.0-dev), GPL-3.0 with the exceptions in `fsmp/EXCEPTIONS`.
- Taken: the collision, the two joints of its own and what they need. Unmodified, CRLF as upstream.
- `../cpp/stand-ins` replaces the few types of the game that they use.

## bullet3

- Upstream: https://github.com/bulletphysics/bullet3, version 3.25, zlib licence (`bullet3/LICENSE.txt`). `btMiniSDF.cpp` is MIT, its text is in the file.
- Taken from `src/`: the 71 source files that the linker uses here, and every header they include.
- **Modified:** `BulletDynamics/ConstraintSolver/btGeneric6DofSpring2Constraint.h` and `.cpp`. They have the change that the plugin's own build makes to them, made by `apply_spring_change.py` from the plugin's `cmake/ports/bullet3/portfile.cmake`. No build runs that script.
