# Third-party code

## SolidCraft

The Sketch tab solves its constraints with the `solidcraft-sketch` and `solidcraft-math` crates from
[SolidCraft](https://github.com/tangency-labs/solidcraft), used under the MIT license (they are offered
under MIT OR Apache-2.0). SheetForge uses the code only, none of the SolidCraft name, logo or icon
artwork, and is not affiliated with the SolidCraft project.

```text
MIT License

Copyright (c) 2026 SolidCraft contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

The toolbar, cards and colours of the Sketch tab are laid out after SolidCraft's interface, whose code is
offered under the same licenses. All icons are SheetForge's own drawings.

## IBM Plex fonts

The app is set in IBM Plex Sans and IBM Plex Mono, Copyright © 2017 IBM Corp., under the SIL Open Font
License 1.1 ([crates/sheetforge/assets/fonts/IBMPlex-OFL.txt](crates/sheetforge/assets/fonts/IBMPlex-OFL.txt)).

## solidcore

SolidCraft's solver builds on parts of its geometry kernel, solidcore (the `solidcore-*` crates in the
same repository), which is licensed under the Apache License 2.0 only (the text is in
[LICENSE-APACHE](LICENSE-APACHE)). Its notice:

```text
solidcore
Copyright (c) 2026 The solidcore contributors

This product is a Rust port (a derivative work) of the SMLib and SM_API
components of USD BRep, https://github.com/NVIDIA-Omniverse/usd-brep
(v1.0.1, commit 3fd5b95), licensed under the Apache License, Version 2.0.
See ATTRIBUTION.md for exactly which upstream material is used.

The upstream work carries the following notice:

  USD BRep is Copyright (c) 2020-2026, NVIDIA CORPORATION & AFFILIATES. All
  rights reserved. NVIDIA-authored portions of this product are licensed under
  the Apache License, Version 2.0, except where otherwise noted.

The upstream SMLib and SM_API source files carry the SPDX header:

  SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
  SPDX-License-Identifier: Apache-2.0

Upstream third-party notices (THIRD_PARTY_NOTICES.md at the pinned commit) cover
OpenUSD, oneTBB, hwloc, MaterialX, OpenSubdiv, CPython, HACL*, pybind11, the
UsdSolid proposals, usd-validation-nvidia, the repo bootstrap scripts and optional
Python GUI tooling. None of those components is part of SMLib or SM_API, and none
is used, ported or redistributed by solidcore, so no further third-party notices
apply.

Modifications: the C++ sources were translated to Rust and restructured (arena
topology, typed ids, error values instead of status codes, explicit kernel
state instead of a global context). Each ported Rust file names the upstream
file(s) it derives from in its header.
```

The other Rust crates SheetForge builds on are listed with their versions in `Cargo.lock`.
