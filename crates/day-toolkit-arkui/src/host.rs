// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! The toolkit duties HarmonyOS exposes only in ArkTS, reached through daybridge arms
//! (docs/bridge.md) rather than the C node shim: the app's color mode (docs/settings.md), the
//! app-icon badge (docs/badge.md), screen-reader announcements (docs/accessibility.md; the C
//! API's announce event needs an `XComponent`'s accessibility provider, which a node tree has
//! none of) and the user's animation scale, which is the reduce-motion setting here. `day build`
//! stages the ArkTS half beside every other bridged crate's, so a duty added here needs no shim
//! or host-page change.

use day_bridge::Support;

/// Force the app's color mode (`Some(true)` dark, `Some(false)` light) or follow the system
/// again (`None`). The change comes back through [`watch_appearance`] like a system switch.
pub(crate) fn set_color_mode(dark: Option<bool>) {
    set_color_mode_native(match dark {
        Some(false) => 0,
        Some(true) => 1,
        None => 2,
    });
}

/// Whether the ArkTS arms are staged into this build (an older host project, or a bare
/// `cargo build`, has none).
pub(crate) fn color_mode_support() -> Support {
    set_color_mode_native_support()
}

/// The system theme's color for every [`day_spec::SystemColor`] role in the light
/// (`dark == false`) or the dark appearance, in wire order (docs/color.md): the `sys.color`
/// resources the ArkTS arm reads through a resource manager whose configuration names that
/// color mode, so the answer does not wait for the app's own configuration to catch up with a
/// `set_color_mode`. `None` for the whole table when the arm is not staged, and per role where
/// the theme has no such color.
pub(crate) fn system_colors(dark: bool) -> Option<[Option<u32>; day_spec::SystemColor::COUNT]> {
    let mut out = [None; day_spec::SystemColor::COUNT];
    for (wire, slot) in out.iter_mut().enumerate() {
        let role = i32::try_from(wire).unwrap_or(i32::MAX);
        *slot = u32::try_from(system_color_native(dark, role).ok()?).ok();
    }
    Some(out)
}

/// Put `count` on the app icon; 0 clears it.
pub(crate) fn set_badge(count: u32) {
    set_badge_native(i32::try_from(count).unwrap_or(i32::MAX));
}

pub(crate) fn badge_support() -> Support {
    set_badge_native_support()
}

/// Speak `text` through the screen reader without moving its focus (docs/accessibility.md);
/// `urgent` interrupts what is being read.
pub(crate) fn announce(text: &str, urgent: bool) {
    announce_native(text, urgent);
}

pub(crate) fn announce_support() -> Support {
    announce_native_support()
}

/// Make `color` the system theme's brand color (`Day.toml [app] tint`, docs/color.md "The app
/// tint"): what a switch, a slider, a progress bar and an emphasized button take theirs from.
/// The theme holds one brand color, so the caller states it again when the color mode changes.
pub(crate) fn set_tint(color: day_spec::Color) {
    let channel = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as i32;
    set_tint_native((channel(color.r) << 16) | (channel(color.g) << 8) | channel(color.b));
}

/// Report every color-mode change the system applies, the app's own override included, as
/// `dark`. Runs `on_change` on Day's UI thread (the ArkTS environment callback is the JS thread,
/// which is that thread, but the stream's callback has to be `Send` either way).
pub(crate) fn watch_appearance(on_change: fn(bool)) {
    let _ = watch_color_mode_native_stream(move |item| {
        if let day_bridge::Item::Value(mode) = item {
            day_reactive::on_main(move || on_change(mode == 1));
        }
    });
}

/// Whether the user turned animations off (docs/accessibility.md): the settings data's
/// `animator_duration_scale` at zero, the key the Android backend reads too. An unstaged arm
/// reads as "not asked".
pub(crate) fn reduce_motion() -> bool {
    reduce_motion_native().unwrap_or(false)
}

pub(crate) fn reduce_motion_support() -> Support {
    reduce_motion_native_support()
}

/// Run `on_change` on Day's UI thread each time the animation scale changes; the caller
/// re-reads [`reduce_motion`] rather than trusting a value that may already be stale by then.
/// Same threading as [`watch_appearance`]: the settings observer fires on the JS thread.
pub(crate) fn watch_reduce_motion(on_change: fn()) {
    let _ = watch_reduce_motion_native_stream(move |item| {
        if let day_bridge::Item::Value(()) = item {
            day_reactive::on_main(on_change);
        }
    });
}

/// The factor the system's text-size setting applies to text (docs/text.md "Text scale"): the
/// configuration's `fontSizeScale`, which ArkUI's fp units already follow. 1.0 when the arm is
/// not staged or the value is unusable.
pub(crate) fn font_scale() -> f64 {
    font_scale_native()
        .ok()
        .filter(|s| s.is_finite() && *s > 0.0)
        .unwrap_or(1.0)
}

/// Run `on_change` on Day's UI thread each time the text-size setting changes; the caller
/// re-reads [`font_scale`].
pub(crate) fn watch_font_scale(on_change: fn()) {
    let _ = watch_font_scale_native_stream(move |item| {
        if let day_bridge::Item::Value(()) = item {
            day_reactive::on_main(on_change);
        }
    });
}

day_bridge::bridge! {
    #[day_bridge::declare]
    extern "day" {
        /// The application context's color mode: 0 light, 1 dark, 2 follow the system.
        fn set_color_mode_native(mode: i32);
        /// The app icon's badge number; 0 clears it.
        fn set_badge_native(count: i32);
        /// The accessibility kit's announcement event: `urgent` interrupts the current speech.
        fn announce_native(text: &str, urgent: bool);
        /// The color mode after every configuration change: 1 dark, 0 light.
        fn watch_color_mode_native(emit: day_bridge::Emit<i32>) -> Result<(), day_bridge::Error>;
        /// Whether the settings data's animation duration scale is zero.
        fn reduce_motion_native() -> Result<bool, day_bridge::Error>;
        /// A tick each time that scale changes; the reader re-queries it.
        fn watch_reduce_motion_native(emit: day_bridge::Emit<()>) -> Result<(), day_bridge::Error>;
        /// The configuration's font size scale (1 at the default text size).
        fn font_scale_native() -> Result<f64, day_bridge::Error>;
        /// A tick each time the font size scale changes; the reader re-queries it.
        fn watch_font_scale_native(emit: day_bridge::Emit<()>) -> Result<(), day_bridge::Error>;
        /// The color of the role with wire number `role` in one color mode as `0xAARRGGBB`,
        /// or -1 where the system theme has no resource for it.
        fn system_color_native(dark: bool, role: i32) -> Result<i64, day_bridge::Error>;
        /// The app's default theme with `rgb` (`0xRRGGBB`) as its brand color.
        fn set_tint_native(rgb: i32);
    }

    #[day_bridge::impl(arkts, platforms = [ohos])]
    arkts!(
        prelude = r#"
            import { common, Configuration, ConfigurationConstant } from '@kit.AbilityKit';
            import { notificationManager } from '@kit.NotificationKit';
            import { accessibility } from '@kit.AccessibilityKit';
            import { BusinessError, settings } from '@kit.BasicServicesKit';
            import { resourceManager } from '@kit.LocalizationKit';
            import { CustomColors, CustomTheme, ThemeControl } from '@kit.ArkUI';
        "#,
        body = r#"
            function dayAppContext(): common.ApplicationContext {
              return (getContext() as common.UIAbilityContext).getApplicationContext();
            }

            export function set_color_mode_native(mode: number): void {
              dayAppContext().setColorMode(
                mode === 1 ? ConfigurationConstant.ColorMode.COLOR_MODE_DARK
                  : mode === 0 ? ConfigurationConstant.ColorMode.COLOR_MODE_LIGHT
                  : ConfigurationConstant.ColorMode.COLOR_MODE_NOT_SET);
            }

            export function set_badge_native(count: number): void {
              notificationManager.setBadgeNumber(count).catch((e: BusinessError) => {
                console.warn(`day-toolkit-arkui: badge ${count}: ${e.code} ${e.message}`);
              });
            }

            export function announce_native(text: string, urgent: boolean): void {
              // Nothing to say to nobody: the event is only sent while a screen reader runs.
              if (!accessibility.isScreenReaderOpenSync()) {
                return;
              }
              const bundle = (getContext() as common.UIAbilityContext).abilityInfo.bundleName;
              const info = new accessibility.EventInfo(
                urgent ? 'announceForAccessibility' : 'announceForAccessibilityNotInterrupt',
                bundle, 'common');
              info.textAnnouncedForAccessibility = text;
              accessibility.sendAccessibilityEvent(info).catch((e: BusinessError) => {
                console.warn(`day-toolkit-arkui: announce: ${e.code} ${e.message}`);
              });
            }

            export function watch_color_mode_native(emit: number): void {
              dayAppContext().on('environment', {
                onConfigurationUpdated: (config: Configuration): void => {
                  if (config.colorMode !== undefined) {
                    watch_color_mode_native_emit(emit,
                      config.colorMode === ConfigurationConstant.ColorMode.COLOR_MODE_DARK ? 1 : 0);
                  }
                },
                onMemoryLevel: (): void => {}
              });
            }

            // The device-shared animation duration scale (the "Remove animations" switch writes
            // 0); unreadable settings data counts as the default scale of 1.
            function dayAnimationScale(): number {
              try {
                const raw = settings.getValueSync(getContext() as common.UIAbilityContext,
                  settings.display.ANIMATOR_DURATION_SCALE, '1', settings.domainName.DEVICE_SHARED);
                const scale = parseFloat(raw);
                return Number.isNaN(scale) ? 1 : scale;
              } catch (err) {
                const e = err as BusinessError;
                console.warn(`day-toolkit-arkui: animation scale: ${e.code} ${e.message}`);
                return 1;
              }
            }

            export function reduce_motion_native(): boolean {
              return dayAnimationScale() <= 0;
            }

            export function watch_reduce_motion_native(emit: number): void {
              settings.registerKeyObserver(getContext() as common.UIAbilityContext,
                settings.display.ANIMATOR_DURATION_SCALE, settings.domainName.DEVICE_SHARED,
                (): void => {
                  watch_reduce_motion_native_emit(emit);
                });
            }
            export function font_scale_native(): number {
              const scale = (getContext() as common.UIAbilityContext).config.fontSizeScale;
              return scale !== undefined && scale > 0 ? scale : 1;
            }
            export function watch_font_scale_native(emit: number): void {
              let last = font_scale_native();
              dayAppContext().on('environment', {
                onConfigurationUpdated: (config: Configuration): void => {
                  if (config.fontSizeScale !== undefined && config.fontSizeScale !== last) {
                    last = config.fontSizeScale;
                    watch_font_scale_native_emit(emit);
                  }
                },
                onMemoryLevel: (): void => {}
              });
            }

            // The SystemColor roles in wire order (day-spec ink.rs) as the theme's sys.color
            // resources; null where the theme has none and Day's own pair stands in.
            function daySystemColorResources(): (Resource | null)[] {
              return [
                $r('sys.color.ohos_id_color_emphasize'),        // Accent
                $r('sys.color.ohos_id_color_text_primary'),     // Text
                $r('sys.color.ohos_id_color_text_secondary'),   // SecondaryText
                $r('sys.color.ohos_id_color_background'),       // Background
                $r('sys.color.ohos_id_color_card_bg'),          // Surface
                $r('sys.color.ohos_id_color_text_tertiary'),    // TertiaryText
                $r('sys.color.ohos_id_color_text_hint'),        // Placeholder
                $r('sys.color.ohos_id_color_text_hyperlink'),   // Link
                $r('sys.color.ohos_id_color_list_separator'),   // Separator
                $r('sys.color.ohos_id_color_button_normal'),    // ControlFill
                $r('sys.color.ohos_id_color_sub_background'),   // GroupedBackground
                $r('sys.color.ohos_id_color_dialog_bg'),        // ElevatedSurface
                $r('sys.color.ohos_id_color_text_highlight_bg'), // Selection
                $r('sys.color.ohos_id_color_warning'),          // Destructive
                null,                                            // Success
                null                                             // Warning
              ];
            }

            // One resource manager per color mode, made once: the base manager with its
            // configuration's color mode replaced.
            const dayColorManagers: Map<boolean, resourceManager.ResourceManager> = new Map();

            function dayColorManager(dark: boolean): resourceManager.ResourceManager {
              const known = dayColorManagers.get(dark);
              if (known !== undefined) {
                return known;
              }
              const base = (getContext() as common.UIAbilityContext).resourceManager;
              const config: resourceManager.Configuration = base.getConfigurationSync();
              config.colorMode = dark ? resourceManager.ColorMode.DARK : resourceManager.ColorMode.LIGHT;
              const manager = base.getOverrideResourceManager(config);
              dayColorManagers.set(dark, manager);
              return manager;
            }

            // The app's theme: the system's, with the brand color replaced.
            class DayTintColors implements CustomColors {
              brand?: ResourceColor;
              constructor(rgb: number) {
                this.brand = rgb;
              }
            }

            class DayTintTheme implements CustomTheme {
              colors?: CustomColors;
              constructor(rgb: number) {
                this.colors = new DayTintColors(rgb);
              }
            }

            export function set_tint_native(rgb: number): void {
              ThemeControl.setDefaultTheme(new DayTintTheme(rgb));
            }

            export function system_color_native(dark: boolean, role: number): number {
              const res: Resource | null | undefined = daySystemColorResources()[role];
              if (res === null || res === undefined) {
                return -1;
              }
              try {
                return dayColorManager(dark).getColorSync(res) >>> 0;
              } catch (err) {
                const e = err as BusinessError;
                console.warn(`day-toolkit-arkui: system color ${role}: ${e.code} ${e.message}`);
                return -1;
              }
            }
        "#,
    );

    #[day_bridge::impl(rust, platforms = [other])]
    fn set_color_mode_native(_mode: i32) {}

    #[day_bridge::impl(rust, platforms = [other])]
    fn set_badge_native(_count: i32) {}

    #[day_bridge::impl(rust, platforms = [other])]
    fn announce_native(_text: &str, _urgent: bool) {}

    #[day_bridge::impl(rust, platforms = [other])]
    fn watch_color_mode_native(_emit: day_bridge::Emit<i32>) -> Result<(), day_bridge::Error> {
        Err(day_bridge::Error::Unsupported)
    }

    #[day_bridge::impl(rust, platforms = [other])]
    fn reduce_motion_native() -> Result<bool, day_bridge::Error> {
        Err(day_bridge::Error::Unsupported)
    }

    #[day_bridge::impl(rust, platforms = [other])]
    fn watch_reduce_motion_native(_emit: day_bridge::Emit<()>) -> Result<(), day_bridge::Error> {
        Err(day_bridge::Error::Unsupported)
    }

    #[day_bridge::impl(rust, platforms = [other])]
    fn font_scale_native() -> Result<f64, day_bridge::Error> {
        Err(day_bridge::Error::Unsupported)
    }

    #[day_bridge::impl(rust, platforms = [other])]
    fn watch_font_scale_native(_emit: day_bridge::Emit<()>) -> Result<(), day_bridge::Error> {
        Err(day_bridge::Error::Unsupported)
    }

    #[day_bridge::impl(rust, platforms = [other])]
    fn system_color_native(_dark: bool, _role: i32) -> Result<i64, day_bridge::Error> {
        Err(day_bridge::Error::Unsupported)
    }

    #[day_bridge::impl(rust, platforms = [other])]
    fn set_tint_native(_rgb: i32) {}
}
