---
title: "Disclosure groups"
description: "Show optional details or form fields inline with a titled control and a two-way expansion binding."
---

<!--
Copyright © The Daybrite Project
SPDX-License-Identifier: CC-BY-SA-4.0
-->

# Disclosure groups

A [`disclosure_group`](https://docs.rs/day-pieces/latest/day_pieces/fn.disclosure_group.html) keeps a title visible and lets the user expand it to reveal page content. Its body can hold a form, text, or another disclosure group.

## Bind the state

A group starts collapsed. Pass a boolean binding to [`DisclosureGroup::expanded`](https://docs.rs/day-pieces/latest/day_pieces/struct.DisclosureGroup.html#method.expanded) to open it initially, observe user actions, or control it from elsewhere.

```rust
let open = Signal::new(true);
let nickname = Signal::new(String::new());
disclosure_group(res::str::layout_disclosure_header(), move || {
    labeled(res::str::layout_disclosure_nickname(), text_field(nickname))
})
.expanded(open)
```

Day builds the body when the group opens and disposes it when it closes. The nickname survives because the surrounding page owns its signal. To remember whether a nested group was open when its parent closed, keep its expansion binding on the page too.

Apply [`.a11y()`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.a11y) and
[`.interaction()`](https://docs.rs/day-pieces/latest/day_pieces/trait.Decorate.html#method.interaction)
directly to the group to name and observe its disclosure control. When Day builds a
separate header, that header receives the label and reports focus, hover and press.
The body keeps its own accessible controls.

## Platform presentation

| Toolkit | Header and interaction |
| --- | --- |
| AppKit | A native push-disclosure button follows the caption. For sections presented together, [`DisclosureGroup::grouped`](https://docs.rs/day-pieces/latest/day_pieces/struct.DisclosureGroup.html#method.grouped) uses a leading disclosure triangle. Both the caption and the button are clickable. |
| UIKit | A full-width button keeps the caption in place while a trailing SF Symbol rotates. The indicator mirrors for right-to-left text and respects Reduce Motion. |
| GTK | `GtkExpander` owns its arrow and content widget. Pointer and keyboard activation update the binding from the expander’s settled state. |
| Qt Widgets | A flat `QToolButton` shows a leading arrow toward the text when closed and downward when open. |
| WinUI | A native `Expander` owns the header and body and exposes the platform’s expand/collapse automation pattern. |
| Android Material | A Material text button spans the row. The trailing chevron points down when closed and up when open. TalkBack can invoke expand or collapse. |
| Web | An HTML `summary` labels its `details` element. Keyboard and pointer activation update the same binding. |
| ArkUI and legacy Windows XAML | A Day button changes its directional icon and toggles the content below it. |

The grouped style is a presentation hint for peer sections. AppKit distinguishes the two styles. Other toolkits keep their usual presentation. Each section owns its expansion state independently. For custom controls, see the [expanded accessibility annotation](/docs/reference/accessibility).
