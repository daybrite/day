// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! day-pieces: the built-in piece library (DESIGN.md §5.3).
//!
//! Every constructor is a plain function returning a piece value; builder methods configure;
//! `build` runs once. Dynamic attributes become seeded bindings writing sparse typed patches
//! through the thread-local tree.
//!
//! The vocabulary is split across sibling modules (one logical group each) and re-exported here,
//! so the public API stays flat (`day_pieces::button`, `day_pieces::stack`, …) regardless of
//! which module a piece is defined in.

day_reactive::tls_root! {
    menus: crate::menus::TlsGroupSlots,
    nav: crate::nav::TlsGroupSlots,
}

pub mod async_image;
pub mod colorpicker;
pub mod combobox;
pub mod datetime;
mod disclosure;
pub use disclosure::{DisclosureGroup, DisclosureGroupBuilder, disclosure_group};
pub mod pager;
pub mod pullrefresh;
pub mod searchfield;
pub mod stepper;
pub use async_image::{AsyncImage, AsyncImageBuilder, async_image};
pub mod render;

// The dynamic piece registry (docs/lite.md §4 in https://github.com/daybrite/day-lite): drive
// pieces by name with loosely-typed values, the surface interpreted languages (day-lite) build
// UIs through.
#[cfg(feature = "dyn-registry")]
pub mod dynreg;
/// `#[day_pieces::builder(FooBuilder)]`: a piece's builder trait, generated from its inherent
/// impl (docs/api-style.md "Typed builders and erasure").
pub use day_core::{Dimension, ElementId, Grow, IntoElementKey, id};
pub use day_macros::builder;

// The piece vocabulary: one logical group per module, re-exported flat (see each module's docs).
mod canvas;
mod commands;
pub use commands::Command;
mod containers;
mod scroll_state;
pub use scroll_state::ScrollState;
mod context;
pub use context::toast;
mod decorators;
mod dialogs;
mod file_access;
pub use file_access::FileAccess;
#[cfg(feature = "conformance")]
pub mod conformance;
mod forms;
mod image;
mod inputs;
/// A drop destination (docs/drag-and-drop.md): what [`Decorate::drop_target`] takes.
pub use day_spec::transfer::Target as DropTarget;
mod inspector;
mod leaves;
mod markdown;
mod menus;
mod nav;
mod shapes;
mod sources;
mod split;
mod status;
mod structure;
mod tabs;
mod tokens;
mod toolbar;
pub use tabs::*;
pub use tokens::*;

pub use canvas::*;
pub use containers::*;
pub use decorators::*;
pub use dialogs::*;
pub use forms::*;
pub use image::*;
pub use inputs::*;
pub use inspector::*;
pub use leaves::*;
pub use markdown::*;
pub use menus::*;
pub use nav::*;
pub use shapes::*;
pub use sources::*;
pub use split::*;
pub use status::{StatusItem, StatusItemHandle, status_item};
pub use structure::*;
mod collection;
pub use collection::*;
// The ambient environment and the `Ambient` state trait (docs/state.md) live in day-core, so an
// app's `*-core` crate (which depends on day-core but not on day-pieces) can `impl Ambient`
// for its view-model. Re-exported here so `day_pieces::environment` and the prelude are unchanged.
pub use day_core::{Ambient, app_environment, environment, focused_environment, with_environment};
// Canvas export (docs/canvas.md "Exporting"): what this toolkit can render a `Drawing` to.
pub use day_core::{CanvasExports, RenderBitmap, RenderPdf, canvas_exports};
pub use toolbar::*;

pub use colorpicker::{ColorPicker, ColorPickerBuilder, PickerIdiom, color_picker};
pub use combobox::{ComboBox, ComboBoxBuilder, combo_box};
pub use datetime::{
    DatePicker, DatePickerBuilder, DayDate, DayTime, TimePicker, TimePickerBuilder, date_picker,
    time_picker,
};
pub use day_localization::NumberFormat;
pub use pager::{Pager, PagerBuilder, PagerState, pager};
pub use pullrefresh::{PullRefresh, PullRefreshBuilder, pull_to_refresh};
pub use searchfield::{SearchBar, SearchField, SearchFieldBuilder, search_field};
pub use stepper::{
    NumberField, NumberFieldBuilder, Stepper, StepperBuilder, StepperIdiom, number_field, stepper,
};

pub mod prelude {
    pub use crate::colorpicker::{ColorPicker, ColorPickerBuilder, PickerIdiom, color_picker};
    pub use crate::combobox::{ComboBox, ComboBoxBuilder, combo_box};
    pub use crate::datetime::{
        DatePicker, DatePickerBuilder, DayDate, DayTime, TimePicker, TimePickerBuilder,
        date_picker, time_picker,
    };
    pub use crate::disclosure::{DisclosureGroup, DisclosureGroupBuilder, disclosure_group};
    pub use crate::pager::{Pager, PagerBuilder, PagerState, pager};
    pub use crate::pullrefresh::{PullRefresh, PullRefreshBuilder, pull_to_refresh};
    pub use crate::searchfield::{SearchBar, SearchField, SearchFieldBuilder, search_field};
    pub use crate::stepper::{
        NumberField, NumberFieldBuilder, Stepper, StepperBuilder, StepperIdiom, number_field,
        stepper,
    };
    pub use crate::{AsyncImage, AsyncImageBuilder, async_image};
    pub use day_localization::NumberFormat;

    pub use crate::{
        Collection, CollectionGrid, CollectionLayout, CollectionSections, CollectionTarget,
        CollectionViewport, Columns, SectionEntry, SectionIndex, SectionKey, SectionSlot,
        collection, grid_layout, indexed_items, section_layout, sectioned_collection,
    };
    pub use crate::{DetailLayout, ListDetail, ScrollState, list_detail};
    pub use crate::{DocumentTabs, TabActions, TabSet, document_tabs};
    pub use day_core::{ElementId, IntoElementKey, id};
    // Model-driven rows (docs/model.md): the store-as-RowSource surface.
    pub use crate::ToolbarEntry;
    pub use crate::routes;
    pub use crate::{
        A11yBuilder, Alert, Ambient, BackRequest, BackResponse, Binding, ButtonBuilder, Canvas,
        CanvasBuilder, ColumnBuilder, Command, Confirm, ContentList, Corner, Cover, Decorate,
        Decorated, Delete, Drag, Draw, FileAccess, FileUrl, Form, FormSection, Grid, GridRow,
        HAlign, Inspector, IntoFocusBinding, IntoFraction, IntoImageSource, IntoReactive, IntoText,
        ItemSlot, LabelBuilder, Labeled, List, ListItem, ListItemBuilder, Loaded, Markdown,
        MarkdownBuilder, MarkdownCode, MenuButton, MenuButtonBuilder, MenuContent, MenuEntry,
        Modifier, Move, NativeRef, Nav, NavContent, NavDrag, NavDrop, NavItem, NavStack, NavStyle,
        NavTitleMode, OpenFile, OpenFiles, OpenFolder, PageStyle, Pan, PathBuilder, Pinch,
        ProgressBuilder, Prompt, Reactive, Reorder, ReorderVerdict, Rotate, Route, RoutePath,
        RowBuilder, RowFit, SaveFile, Search, SearchReveal, Sections, SelectedText, ShapeKind,
        ShapePiece, Share, ShareAction, StatusItem, Surface, SwipeAction, TextBuilder, VAlign,
        VectorWeight, When, ZStack, adaptive, alert, app_environment, app_menu, arc, button,
        canvas, capsule, circle, column, confirm, cover, current_route, divider, dock_menu, each,
        ellipse, environment, focused_environment, form, grid, grid_row, image, inspector, item,
        items, keyed, label, labeled, line, link, list, list_item, load, markdown, menu_button,
        menu_item, menu_role, menu_separator, nav, nav_back, nav_items, nav_link, nav_link_to,
        nav_stack, navigate, navigate_to, open_file, open_files, open_folder, open_link, picker,
        picker_optional, polygon, progress, prompt, rectangle, rounded_rectangle, route,
        route_param, route_params, row, save_file, scroll, section, secure_field, segment, shape,
        shape_group, shape_group_fn, share_action, share_support, slider, spacer, spinner, split,
        status_item, sub_menu, swipe_action, switch, symbol_label, text_area, text_field, toggle,
        toolbar_button, toolbar_label, toolbar_menu, toolbar_segmented, toolbar_separator,
        toolbar_toggle, vector, when, with_environment, zstack,
    };
    pub use crate::{DropTarget, InteractionState};
    pub use crate::{Radius, Space, TextPreset};
    pub use crate::{TextStyle, toast};
    // Canvas export (docs/canvas.md "Exporting"): record a drawing once, render it to a bitmap
    // or a PDF through the toolkit's own painter, and ask what this target can do first.
    pub use crate::{CanvasExports, Drawing, PdfDocument, canvas_exports};
    // The color a view is drawn in (docs/color.md): a fixed `Color`, a light/dark pair or a
    // platform role, accepted by every color parameter; `day::resolve(ink)` reads one.
    pub use day_spec::{ExportError, Ink, Palette, SystemColor};
    // The hierarchical tree (docs/tree.md): the piece, its sources, and its verdict enum.
    pub use crate::{
        Branches, MoveVerdict, NodeSource, TreeBuilder, TreeConn, TreePiece, branches, tree,
    };
    // Typed builder traits (docs/api-style.md "Typed builders and erasure"): each piece's own
    // builders, forwarded through `Decorated` so they still chain after a generic modifier. A
    // piece implements exactly one, so the names they share (`title`, `style`, `align`, …) never
    // become ambiguous at a call site. (`LabelBuilder`, `ButtonBuilder`, `ColumnBuilder` and
    // `RowBuilder` sit in the list above, in alphabetical company.)
    pub use crate::{
        AdaptiveBuilder, CoverBuilder, DividerBuilder, FormSectionBuilder, GridBuilder,
        GridRowBuilder, ImageBuilder, InspectorBuilder, LanesBuilder, ListBuilder, NavBuilder,
        NavStackBuilder, PickerBuilder, ScrollBuilder, ShapePieceBuilder, SliderBuilder,
        SplitBuilder, TextAreaBuilder, TextFieldBuilder, ToggleBuilder, VectorBuilder, WhenBuilder,
        ZStackBuilder,
    };
    #[cfg(feature = "model")]
    pub use crate::{ModelSlot, Rows, StoreRows, StoreTree, StoreTrees};
    pub use crate::{Picker, TextArea};
    pub use day_core::{
        Alignment, AnyPiece, BuildCx, Dimension, Either, Grow, Piece, PieceFn, PieceSeq, RNode,
        ScrollTarget, announce, announce_urgent, invalidate_size, open_url, piece_fn,
        with_animation,
    };
    pub use day_geometry::{
        Affine, Angle, Animatable, Color, Insets, Point, Rect, Size, Transform,
    };
    pub use day_reactive::{
        AnyBinding, AsyncData, AsyncDataOptions, Effect, LoadState, Memo, Scope, Setter, Signal,
        Trigger, batch, bind, untrack, watch,
    };
    // `Nav::presentation` takes one (docs/size-classes.md); apps that leave the
    // presentation automatic never name it.
    pub use day_spec::props::NavPresentation;
    pub use day_spec::props::PickerStyle;
    pub use day_spec::props::RowHeight;
    pub use day_spec::props::ToggleStyle;
    // Lists and scroll views (docs/list.md, docs/scroll.md): where a row lands, what a scroll
    // view does with the keyboard, and where user-driven scrolling stands.
    pub use crate::{Lanes, RowTarget, lanes};
    pub use day_spec::props::{KeyboardDismiss, KeyboardTaps};
    pub use day_spec::props::{PaneEdge, SplitAxis};
    pub use day_spec::props::{TextAlign, Truncation};
    pub use day_spec::{AnimSpec, Curve};
    pub use day_spec::{AssetName, FontFamily, ImageName};
    pub use day_spec::{DragAxis, DragPhase, Edges, GestureKind};
    // Raw contacts and the input kind (docs/gestures.md "Touches", "Input kind").
    pub use day_spec::{PointerKind, Touch, TouchPhase};
    pub use day_spec::{RowAlign, ScrollPhase};
    // Text entry (docs/textfield.md): what a field collects and what its action key says.
    pub use day_spec::{
        BlendMode, Border, ColorMatrix, ConicGradient, Corners, DrawOp, LayerStyle, LinearGradient,
        Paint, RadialGradient, Shadow, Shape, TextAnchor, TextVAlign, UnitPoint,
    };
    pub use day_spec::{InputPurpose, SubmitLabel};
    // Canvas fonts and the platform font list (docs/fonts.md).
    pub use day_spec::{CanvasFont, CanvasRenderer, FontFace, FontFamilyInfo, TextMetrics};
    pub use day_spec::{Font, FontSpec, FontWeight, MaterialType, Role};
    // The styled-text document (docs/texteditor.md): what `.markdown()` parses into, what a
    // label's runs are, and what `day-piece-text-editor` edits, plus the Markdown / HTML / RTF
    // codecs over it.
    pub use day_spec::{
        Decoration, DecorationStyle, ListStyle, ParagraphRun, ParagraphStyle, RunStyle, StyledText,
        TextRun,
    };
    pub use day_spec::{LabelStyle, ToolbarItem, ToolbarItemKind, ToolbarPlacement, ToolbarValue};
    pub use day_spec::{MenuBarRole, MenuItem, MenuRole, Shortcut};
    pub use std::time::Duration;
}
