# Third-party and reused code

H.A.V.O.C. for the Raspberry Pi is licensed under the GNU General Public License, version 3 or later
(`LICENSE`); `crates/havoc`, the game's own code, is MIT.

## The Monitor tier (`crates/shara-crt/src/monitor`, `crates/shara-crt/shaders/mon_*`)

- **Chopper 2** (`../chopper2`, GPL-3.0-or-later, same author): the monitor is its `crates/chopper2-crt`
  at commit `60f71b8` (`monitor_rt.rs`, `model.rs`, the `mon_*` shaders and the Vulkan round them), with
  the helpers it used from `crates/chopper2-gpu` in `monitor/support.rs`. Changed here: the tube's face
  takes the picture rectangle's shape, and the presenter of `shara-crt` hosts it as a tier.
- **IMPACT HD** (`../impactpihd`, GPL-3.0-or-later, same author): Chopper 2's monitor is its Monitor
  tier (`crates/ihd-crt`).
- **RayTracedGL1** (MIT, copyright 2020 Sultim Tsyrendashiev): IMPACT HD's Monitor tier is ported from
  its CRT monitor (`CrtMonitor.cpp`, `EfCrtMon*.comp`). Its licence:

      MIT License

      Copyright (c) 2020 Sultim Tsyrendashiev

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
