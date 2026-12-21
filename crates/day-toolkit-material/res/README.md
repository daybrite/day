# Material control resources

Apps and pieces supply SVGs through `resource/vectors/`. The Day CLI generates
Android drawables for the current build. This directory only contains resources
used directly by the toolkit’s native controls.

`drawable/day_nav_menu.xml` and `drawable/day_nav_menu_open.xml` are the navigation host's menu
button (docs/navigation.md "The navigation menu"): Material Symbols `menu` and `menu_open`, by
Google under the [Apache License 2.0](../LICENSE-Material-Symbols.txt), mirrored in right-to-left layouts.
