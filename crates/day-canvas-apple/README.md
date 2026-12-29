<!--
Copyright © The Daybrite Project
SPDX-License-Identifier: MPL-2.0
-->

# day-canvas-apple

Day's canvas on iOS and macOS.

[Day](https://daybrite.dev/docs/) is a Rust framework for building apps with native desktop and
mobile controls, plus HTML controls on the web.

> [!NOTE]
> **Usually an indirect dependency.** You are unlikely to import this crate directly in an app.
> [`day-toolkit-uikit`](https://github.com/daybrite/day/tree/main/crates/day-toolkit-uikit) and
> [`day-toolkit-appkit`](https://github.com/daybrite/day/tree/main/crates/day-toolkit-appkit) use
> it as part of their implementation.

The crate has two painters for the same drawing. One uses Core Graphics, and also exports PNG and
PDF. The other draws on the GPU through a hosted SwiftUI `Canvas`, for drawings that animate or
have many operations. The canvas guide describes when each one is used.

## Documentation

- [Canvas](https://daybrite.dev/docs/reference/canvas/)
- [iOS platform guide](https://daybrite.dev/docs/reference/platforms/ios-uikit/)
- [macOS platform guide](https://daybrite.dev/docs/reference/platforms/macos-appkit/)
- [Rust API source](https://github.com/daybrite/day/blob/main/crates/day-canvas-apple/src/lib.rs)

[Source](https://github.com/daybrite/day/tree/main/crates/day-canvas-apple) ·
[Contributing](https://daybrite.dev/contributing/setup/) · [MPL-2.0
license](https://github.com/daybrite/day/blob/main/LICENSE)
