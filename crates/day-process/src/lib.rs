// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! What a Day process has before, and without, a user interface: its identity and directories,
//! the services that start with it, native notification delivery, and the panic guard every
//! foreign entry point runs through. It also holds the two small codecs the crates above share,
//! [`base64`] and [`sha256`], because it is the one crate below all of them.
//!
//! Nothing here depends on the widget tree, a toolkit or the reactive runtime, so a background
//! worker, a push handler, an app extension or a command-line tool links this crate alone.
//! `day-spec` and `day-core` build on it.
//!
//! Exactly one copy of this crate may be linked into a process: the registries below are
//! link-time slices, and a second copy would have its own, which the host never runs. The
//! manifest's `links` key makes Cargo refuse a dependency graph that resolves two.

pub use linkme;

/// How fully a platform provides something a caller asks about.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Support {
    Native,
    Emulated,
    /// The default: what an unimplemented capability answers everywhere.
    #[default]
    Unsupported,
}

/// Containment for FFI entry points: native callbacks, JNI up-calls, posted-closure
/// trampolines. A Rust panic unwinding out of an `extern "C"` frame is undefined
/// behavior (an abort), so every backend trampoline runs its body through
/// [`ffi_guard::contain`]: a caught panic is reported, the installed recovery hook
/// restores runtime coherence (day-core installs the reactive runtime's
/// `recover_from_panic` at boot), and the given default is returned.
pub mod ffi_guard {
    use std::sync::OnceLock;

    static RECOVERY: OnceLock<fn()> = OnceLock::new();

    /// Install the post-panic recovery hook (idempotent; first install wins). day-core
    /// registers `day_reactive::recover_from_panic` here so a contained panic cannot
    /// leave the reactive observer stack stranded.
    pub fn set_recovery(f: fn()) {
        let _ = RECOVERY.set(f);
    }

    /// Run `f`, containing any panic; on panic, report, run the recovery hook, and
    /// return `default`.
    pub fn contain<R>(default: R, f: impl FnOnce() -> R) -> R {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
            Ok(r) => r,
            Err(payload) => {
                let msg = payload
                    .downcast_ref::<&str>()
                    .map(std::string::ToString::to_string)
                    .or_else(|| payload.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "<non-string panic>".into());
                log::error!("panic contained at an FFI boundary: {msg}");
                if let Some(recover) = RECOVERY.get() {
                    recover();
                }
                default
            }
        }
    }
}

/// Process services that must initialize before a window or reactive tree exists.
///
/// Optional parts register initializers at link time. Initializers run on the native startup
/// thread once per process and must return promptly. They may register OS callbacks; they must
/// not access UI signals or mount widgets. Android services can initialize this registry after
/// attaching the JVM without starting an Activity.
pub mod services {
    use std::sync::Once;

    /// A process initializer supplied by an optional part.
    pub struct Service {
        pub name: &'static str,
        pub initialize: fn(),
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[linkme::distributed_slice]
    pub static SERVICES: [Service];

    /// Initialize linked process services. A native host calls this after its runtime is ready.
    pub fn initialize() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            #[cfg(not(target_arch = "wasm32"))]
            for service in SERVICES {
                (service.initialize)();
            }
        });
    }

    /// Native notification delivery before or after a window exists. Handlers must return promptly
    /// and use a main-thread setter to update UI state. Payloads are JSON from the platform.
    #[derive(Clone)]
    pub enum NotificationEvent {
        Registered(Vec<u8>),
        RegistrationFailed(String),
        Received { payload: String, opened: bool },
    }

    impl std::fmt::Debug for NotificationEvent {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self {
                Self::Registered(_) => f.debug_tuple("Registered").finish_non_exhaustive(),
                Self::RegistrationFailed(error) => {
                    f.debug_tuple("RegistrationFailed").field(error).finish()
                }
                Self::Received { opened, .. } => f
                    .debug_struct("Received")
                    .field("opened", opened)
                    .finish_non_exhaustive(),
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[linkme::distributed_slice]
    pub static NOTIFICATION_HANDLERS: [fn(&NotificationEvent)];

    /// Forward a native delegate callback to linked optional parts.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "public signature; toolkits hand over the event they built"
    )]
    pub fn notification(event: NotificationEvent) {
        #[cfg(not(target_arch = "wasm32"))]
        for handler in NOTIFICATION_HANDLERS {
            handler(&event);
        }
        #[cfg(target_arch = "wasm32")]
        let _ = event;
    }
}

/// A route requested from outside the user interface, at any lifecycle stage, from any thread:
/// the rail a notification tap or a shortcut navigates through (docs/notify.md).
///
/// The request is buffered here, below the UI, so a part that receives a tap in a process with
/// no window yet (Android delivers one on a JNI thread, Apple on a delegate callback, and both can
/// arrive before the app has launched) records it without linking the navigation code. The UI
/// runtime takes the buffer once routes exist and installs a notifier to hear about later
/// requests. The newest request wins: a user who taps twice gets the second destination.
pub mod routes {
    use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

    static REQUESTED: Mutex<Option<String>> = Mutex::new(None);
    static NOTIFIER: OnceLock<fn()> = OnceLock::new();

    fn slot() -> MutexGuard<'static, Option<String>> {
        // A panic while holding this lock would otherwise wedge every later navigation; the
        // buffer is one `Option<String>`, so recovering the value is always safe.
        REQUESTED.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ask the app to navigate to `route`. An empty route is ignored.
    pub fn request(route: &str) {
        if route.is_empty() {
            return;
        }
        *slot() = Some(route.to_owned());
        if let Some(notify) = NOTIFIER.get() {
            notify();
        }
    }

    /// The buffered route, left in place.
    #[must_use]
    pub fn requested() -> Option<String> {
        slot().clone()
    }

    /// Take the buffered route, if any.
    #[must_use]
    pub fn take() -> Option<String> {
        slot().take()
    }

    /// Install the function called after each [`request`], on the requesting thread. The UI
    /// runtime installs one that applies the route on its own thread. The first install wins.
    pub fn set_notifier(notify: fn()) {
        let _ = NOTIFIER.set(notify);
    }
}

// ---------------------------------------------------------------------------
// App directories (docs/fs.md "Where files live")
// ---------------------------------------------------------------------------

/// Where an app keeps its own files: its data, cache and configuration directories, each a
/// folder named after the app id in the place its platform sets aside for that kind of file
/// (docs/fs.md "Where files live"). Every Day crate that stores files resolves them here, so an
/// app's database, documents, caches, settings file and remembered window frames sit together
/// and apart from every other app's.
///
/// These only resolve paths; nothing is created until something is written. Each is `None` where
/// the platform has no such directory: the web, or an Android or HarmonyOS process whose host
/// passed none.
pub mod storage {
    use std::path::PathBuf;

    /// The app's id, `[app] id` from Day.toml: `DAY_APP_ID` from `day launch`, else the value
    /// `day build` baked in, else the executable's name (a test binary or a bare `cargo run`).
    /// Made safe as a single folder name.
    #[must_use]
    pub fn app_id() -> String {
        std::env::var("DAY_APP_ID")
            .ok()
            .filter(|id| !id.is_empty())
            .or_else(|| {
                option_env!("DAY_APP_ID")
                    .filter(|id| !id.is_empty())
                    .map(str::to_owned)
            })
            .or_else(|| {
                let exe = std::env::current_exe().ok()?;
                exe.file_stem()?.to_str().map(str::to_owned)
            })
            .map_or_else(|| "day-app".to_owned(), |id| folder_name(&id))
    }

    /// The app's data directory, for what it cannot recreate: databases, documents, downloads
    /// the user kept. Application Support on Apple platforms (inside the container when
    /// sandboxed), `%LOCALAPPDATA%` on Windows, `$XDG_DATA_HOME` on Linux, the app's files
    /// directory on Android and HarmonyOS. `DAY_DATA_DIR` replaces it.
    #[must_use]
    pub fn data_dir() -> Option<PathBuf> {
        resolve(Dir::Data, Os::HOST, &app_id(), &env_path)
    }

    /// [`data_dir`] for the app `app_id` rather than this process's own: a host that keeps a
    /// folder per hosted app (a day-lite superapp, a crash reporter's store), or a tool finding
    /// where an app it launched writes. On Android and HarmonyOS, where the host's directory is
    /// already the one app's, the id changes nothing.
    #[must_use]
    pub fn data_dir_for(app_id: &str) -> Option<PathBuf> {
        resolve(Dir::Data, Os::HOST, &folder_name(app_id), &env_path)
    }

    /// The app's cache directory, for what it can fetch or compute again: the system may clear
    /// it, and backups skip it. Caches on Apple platforms, `%LOCALAPPDATA%\<id>\cache` on
    /// Windows, `$XDG_CACHE_HOME` on Linux, the app's cache directory on Android and HarmonyOS.
    /// `DAY_CACHE_DIR` replaces it; with only `DAY_DATA_DIR` set it is that directory's `cache`.
    #[must_use]
    pub fn cache_dir() -> Option<PathBuf> {
        resolve(Dir::Cache, Os::HOST, &app_id(), &env_path)
    }

    /// The app's configuration directory, for small settings files: Application Support on
    /// Apple platforms (whose preferences proper are the user defaults), the roaming
    /// `%APPDATA%` on Windows, `$XDG_CONFIG_HOME` on Linux. With `DAY_DATA_DIR` set (as the
    /// Android and HarmonyOS hosts do) it is that directory's `config`.
    #[must_use]
    pub fn config_dir() -> Option<PathBuf> {
        resolve(Dir::Config, Os::HOST, &app_id(), &env_path)
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Dir {
        Data,
        Cache,
        Config,
    }

    /// The platform families whose conventions differ.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Os {
        /// macOS and iOS: `~/Library`, which is the app's container when sandboxed.
        Apple,
        Windows,
        /// Android and HarmonyOS: the host passes the app's private directories.
        Hosted,
        /// Linux and the BSDs: the XDG base directories.
        Unix,
        Web,
    }

    impl Os {
        const HOST: Os = if cfg!(any(target_os = "macos", target_os = "ios")) {
            Os::Apple
        } else if cfg!(target_os = "windows") {
            Os::Windows
        } else if cfg!(any(target_os = "android", target_env = "ohos")) {
            Os::Hosted
        } else if cfg!(target_family = "wasm") {
            Os::Web
        } else {
            Os::Unix
        };
    }

    #[cfg(target_os = "android")]
    static HOST_DIRS: std::sync::OnceLock<(PathBuf, PathBuf)> = std::sync::OnceLock::new();

    /// Supply the application's private storage roots during Android process startup, including
    /// a `WorkManager` launch before the first Activity. Explicit directory overrides take precedence.
    #[cfg(target_os = "android")]
    pub fn initialize_android_directories(data: PathBuf, cache: PathBuf) {
        if data.is_absolute() && cache.is_absolute() {
            let _ = HOST_DIRS.set((data, cache));
        }
    }

    /// An environment variable naming a directory: set, non-empty and absolute, else ignored.
    fn absolute_env_dir(name: &str) -> Option<PathBuf> {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    }

    #[cfg(not(target_os = "android"))]
    use absolute_env_dir as env_path;

    #[cfg(target_os = "android")]
    fn env_path(name: &str) -> Option<PathBuf> {
        absolute_env_dir(name).or_else(|| {
            let (data, cache) = HOST_DIRS.get()?;
            match name {
                "DAY_DATA_DIR" => Some(data.clone()),
                // An explicit data override relocates the cache too unless it has its own override.
                "DAY_CACHE_DIR" if absolute_env_dir("DAY_DATA_DIR").is_none() => {
                    Some(cache.clone())
                }
                _ => None,
            }
        })
    }

    /// One folder name: no separators, no `.`/`..`, nothing a filesystem rejects.
    fn folder_name(id: &str) -> String {
        let name: String = id
            .chars()
            .map(|c| match c {
                '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
                c if c.is_control() => '_',
                c => c,
            })
            .collect();
        match name.trim() {
            "" | "." | ".." => "day-app".to_owned(),
            name => name.to_owned(),
        }
    }

    /// The pure resolution, over a platform and an environment, so every platform's rules are
    /// testable on any host.
    fn resolve(
        dir: Dir,
        os: Os,
        id: &str,
        var: &dyn Fn(&str) -> Option<PathBuf>,
    ) -> Option<PathBuf> {
        // The explicit overrides: a mobile host's own directories, or a test's scratch root.
        if dir == Dir::Cache
            && let Some(cache) = var("DAY_CACHE_DIR")
        {
            return Some(cache);
        }
        if let Some(data) = var("DAY_DATA_DIR") {
            return Some(match dir {
                Dir::Data => data,
                Dir::Cache => data.join("cache"),
                Dir::Config => data.join("config"),
            });
        }
        let home = || var("HOME");
        match os {
            // One expression serves sandboxed and unsandboxed apps: inside the App Sandbox,
            // and always on iOS, `HOME` is the container's Data folder, so the same Library
            // path lands inside it. Apple asks for a bundle-id folder within Application
            // Support and Caches either way. XDG variables are ignored here: a Finder launch
            // never sees a shell's, so honoring them would split one app's data across two
            // places depending on how it was started.
            Os::Apple => {
                let library = home()?.join("Library");
                let base = match dir {
                    Dir::Data | Dir::Config => library.join("Application Support"),
                    Dir::Cache => library.join("Caches"),
                };
                Some(base.join(id))
            }
            // Local for data and caches: a database or cache roams badly, and a DPAPI-sealed
            // file cannot be read on another machine. Roaming for the small settings files.
            Os::Windows => {
                let profile = |leaf: &str| Some(var("USERPROFILE")?.join("AppData").join(leaf));
                let local = || var("LOCALAPPDATA").or_else(|| profile("Local"));
                match dir {
                    Dir::Data => Some(local()?.join(id)),
                    Dir::Cache => Some(local()?.join(id).join("cache")),
                    Dir::Config => Some(var("APPDATA").or_else(|| profile("Roaming"))?.join(id)),
                }
            }
            Os::Unix => {
                let (xdg, fallback) = match dir {
                    Dir::Data => ("XDG_DATA_HOME", ".local/share"),
                    Dir::Cache => ("XDG_CACHE_HOME", ".cache"),
                    Dir::Config => ("XDG_CONFIG_HOME", ".config"),
                };
                Some(var(xdg).or_else(|| Some(home()?.join(fallback)))?.join(id))
            }
            Os::Hosted | Os::Web => None,
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::collections::HashMap;

        /// The resolved path as text. `Path::join` uses the host's separator, so on a Windows host
        /// another platform's path comes back with `\` between the joined parts; the expectations
        /// are that platform's own, so its separators are compared as `/`.
        fn at(os: Os, dir: Dir, vars: &[(&str, &str)]) -> Option<String> {
            let vars: HashMap<&str, &str> = vars.iter().copied().collect();
            let var = |name: &str| vars.get(name).map(PathBuf::from);
            resolve(dir, os, "dev.example.notes", &var).map(|p| {
                let text = p.display().to_string();
                if os == Os::Windows {
                    text
                } else {
                    text.replace('\\', "/")
                }
            })
        }

        #[test]
        fn apple_uses_library_folders_named_for_the_app() {
            let home = [("HOME", "/Users/ada"), ("XDG_DATA_HOME", "/Users/ada/.xdg")];
            let support = "/Users/ada/Library/Application Support/dev.example.notes";
            assert_eq!(at(Os::Apple, Dir::Data, &home).as_deref(), Some(support));
            assert_eq!(at(Os::Apple, Dir::Config, &home).as_deref(), Some(support));
            assert_eq!(
                at(Os::Apple, Dir::Cache, &home).as_deref(),
                Some("/Users/ada/Library/Caches/dev.example.notes")
            );
            // A sandboxed app's HOME is its container, so its folders land inside it.
            let container = [(
                "HOME",
                "/Users/ada/Library/Containers/dev.example.notes/Data",
            )];
            assert_eq!(
                at(Os::Apple, Dir::Data, &container).as_deref(),
                Some(
                    "/Users/ada/Library/Containers/dev.example.notes/Data/Library/Application Support/dev.example.notes"
                )
            );
        }

        #[test]
        fn windows_keeps_data_local_and_settings_roaming() {
            let vars = [
                ("LOCALAPPDATA", r"C:\Users\ada\AppData\Local"),
                ("APPDATA", r"C:\Users\ada\AppData\Roaming"),
            ];
            let data = at(Os::Windows, Dir::Data, &vars).unwrap_or_default();
            assert!(data.starts_with(r"C:\Users\ada\AppData\Local"), "{data}");
            assert!(data.ends_with("dev.example.notes"), "{data}");
            let cache = at(Os::Windows, Dir::Cache, &vars).unwrap_or_default();
            assert!(cache.ends_with("cache"), "{cache}");
            let config = at(Os::Windows, Dir::Config, &vars).unwrap_or_default();
            assert!(
                config.starts_with(r"C:\Users\ada\AppData\Roaming"),
                "{config}"
            );
        }

        #[test]
        fn unix_follows_xdg_then_home() {
            let xdg = [
                ("HOME", "/home/ada"),
                ("XDG_DATA_HOME", "/data"),
                ("XDG_CACHE_HOME", "/cache"),
                ("XDG_CONFIG_HOME", "/config"),
            ];
            assert_eq!(
                at(Os::Unix, Dir::Data, &xdg).as_deref(),
                Some("/data/dev.example.notes")
            );
            assert_eq!(
                at(Os::Unix, Dir::Cache, &xdg).as_deref(),
                Some("/cache/dev.example.notes")
            );
            assert_eq!(
                at(Os::Unix, Dir::Config, &xdg).as_deref(),
                Some("/config/dev.example.notes")
            );
            let home = [("HOME", "/home/ada")];
            assert_eq!(
                at(Os::Unix, Dir::Data, &home).as_deref(),
                Some("/home/ada/.local/share/dev.example.notes")
            );
            assert_eq!(
                at(Os::Unix, Dir::Cache, &home).as_deref(),
                Some("/home/ada/.cache/dev.example.notes")
            );
            assert_eq!(
                at(Os::Unix, Dir::Config, &home).as_deref(),
                Some("/home/ada/.config/dev.example.notes")
            );
        }

        #[test]
        fn hosts_and_tests_override_every_platform() {
            let host = [
                ("DAY_DATA_DIR", "/data/user/0/dev.example.notes/files"),
                ("DAY_CACHE_DIR", "/data/user/0/dev.example.notes/cache"),
            ];
            for os in [Os::Hosted, Os::Apple, Os::Windows, Os::Unix] {
                assert_eq!(
                    at(os, Dir::Data, &host).as_deref(),
                    Some("/data/user/0/dev.example.notes/files")
                );
                assert_eq!(
                    at(os, Dir::Cache, &host).as_deref(),
                    Some("/data/user/0/dev.example.notes/cache")
                );
            }
            let scratch = [("HOME", "/Users/ada"), ("DAY_DATA_DIR", "/tmp/run")];
            assert_eq!(
                at(Os::Apple, Dir::Cache, &scratch).as_deref(),
                Some("/tmp/run/cache")
            );
            assert_eq!(
                at(Os::Apple, Dir::Config, &scratch).as_deref(),
                Some("/tmp/run/config")
            );
            // Without a host directory there is nowhere to put anything.
            assert_eq!(at(Os::Hosted, Dir::Data, &[("HOME", "/")]), None);
            assert_eq!(at(Os::Web, Dir::Data, &[("HOME", "/")]), None);
        }

        #[test]
        fn app_ids_become_one_folder_name() {
            assert_eq!(folder_name("dev.daybrite.news"), "dev.daybrite.news");
            assert_eq!(folder_name("a/b\\c:d"), "a_b_c_d");
            assert_eq!(folder_name(".."), "day-app");
            assert_eq!(folder_name(""), "day-app");
        }
    }
}

/// Standard base64 (RFC 4648 §4), the one copy every Day crate uses.
///
/// It lives here because this crate is below all of them: the dayscript engine and the CLI
/// that drives it, the clipboard's Android arm, the HTTP client's pins and credentials, and the
/// keychain's Linux store each need a few lines of it and none needs a codec crate.
pub mod base64 {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    /// Encode `bytes`, with padding.
    #[must_use]
    pub fn encode(bytes: &[u8]) -> String {
        let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
        for chunk in bytes.chunks(3) {
            let b = [
                chunk[0],
                chunk.get(1).copied().unwrap_or(0),
                chunk.get(2).copied().unwrap_or(0),
            ];
            let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
            out.push(ALPHABET[((n >> 18) & 63) as usize] as char);
            out.push(ALPHABET[((n >> 12) & 63) as usize] as char);
            out.push(if chunk.len() > 1 {
                ALPHABET[((n >> 6) & 63) as usize] as char
            } else {
                '='
            });
            out.push(if chunk.len() > 2 {
                ALPHABET[(n & 63) as usize] as char
            } else {
                '='
            });
        }
        out
    }

    /// Decode `text`. Padding may be left off, and spaces, tabs and line breaks are skipped, so
    /// a wrapped PEM body and an unpadded pin both decode. `None` for anything else: a
    /// character outside the alphabet, data after the padding, padding that does not complete
    /// a group of four, or a length no encoder produces.
    #[must_use]
    pub fn decode(text: &str) -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(text.len() / 4 * 3 + 2);
        let (mut acc, mut bits) = (0u32, 0u32);
        let (mut sextets, mut padding) = (0usize, 0usize);
        for c in text.bytes() {
            let value = match c {
                b' ' | b'\t' | b'\r' | b'\n' => continue,
                b'=' => {
                    padding += 1;
                    continue;
                }
                _ if padding > 0 => return None,
                b'A'..=b'Z' => c - b'A',
                b'a'..=b'z' => c - b'a' + 26,
                b'0'..=b'9' => c - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => return None,
            };
            sextets += 1;
            acc = (acc << 6) | u32::from(value);
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((acc >> bits) as u8);
                acc &= (1 << bits) - 1;
            }
        }
        // One sextet alone carries no byte, and padding, where written, fills the last group.
        let whole = sextets % 4 != 1;
        let padded = padding == 0 || (padding <= 2 && (sextets + padding).is_multiple_of(4));
        (whole && padded).then_some(out)
    }

    #[cfg(test)]
    mod tests {
        use super::{decode, encode};

        /// RFC 4648 §10: the vectors are the prefixes of one six-byte word.
        #[test]
        fn known_vectors() {
            let plain = b"foobar";
            let texts = [
                "", "Zg==", "Zm8=", "Zm9v", "Zm9vYg==", "Zm9vYmE=", "Zm9vYmFy",
            ];
            for (n, text) in texts.into_iter().enumerate() {
                assert_eq!(encode(&plain[..n]), text);
                assert_eq!(decode(text).as_deref(), Some(&plain[..n]));
            }
        }

        #[test]
        fn every_byte_round_trips() {
            let all: Vec<u8> = (0..=255).collect();
            assert_eq!(decode(&encode(&all)), Some(all.clone()));
            for n in 0..8 {
                assert_eq!(decode(&encode(&all[..n])).as_deref(), Some(&all[..n]));
            }
        }

        #[test]
        fn padding_is_optional_and_whitespace_is_skipped() {
            assert_eq!(decode("Zg").as_deref(), Some(&b"f"[..]));
            assert_eq!(decode("Zm9vYg").as_deref(), Some(&b"foob"[..]));
            assert_eq!(decode("Zm9v\r\nYmFy\n").as_deref(), Some(&b"foobar"[..]));
            assert_eq!(decode(" Zm9v\tYg== ").as_deref(), Some(&b"foob"[..]));
        }

        #[test]
        fn malformed_text_is_rejected() {
            assert_eq!(decode("Zg="), None);
            assert_eq!(decode("Zg==Zg=="), None);
            assert_eq!(decode("Z==="), None);
            assert_eq!(decode("Z"), None);
            assert_eq!(decode("Zm9vY"), None);
            assert_eq!(decode("Zm8=="), None);
            assert_eq!(decode("===="), None);
            assert_eq!(decode("Zm9!"), None);
        }
    }
}

/// SHA-256 (FIPS 180-4), the one copy every Day crate uses.
///
/// Written from the specification in portable Rust, with its test vectors below. It names
/// files after keys, checks a download against the digest its caller gave, pins a
/// certificate's public key and fingerprints build output. It uses no processor SHA
/// instructions, so it is slower than a library that does; Day hashes nothing where that
/// decides anything.
pub mod sha256 {
    const K: [u32; 64] = [
        0x428a_2f98,
        0x7137_4491,
        0xb5c0_fbcf,
        0xe9b5_dba5,
        0x3956_c25b,
        0x59f1_11f1,
        0x923f_82a4,
        0xab1c_5ed5,
        0xd807_aa98,
        0x1283_5b01,
        0x2431_85be,
        0x550c_7dc3,
        0x72be_5d74,
        0x80de_b1fe,
        0x9bdc_06a7,
        0xc19b_f174,
        0xe49b_69c1,
        0xefbe_4786,
        0x0fc1_9dc6,
        0x240c_a1cc,
        0x2de9_2c6f,
        0x4a74_84aa,
        0x5cb0_a9dc,
        0x76f9_88da,
        0x983e_5152,
        0xa831_c66d,
        0xb003_27c8,
        0xbf59_7fc7,
        0xc6e0_0bf3,
        0xd5a7_9147,
        0x06ca_6351,
        0x1429_2967,
        0x27b7_0a85,
        0x2e1b_2138,
        0x4d2c_6dfc,
        0x5338_0d13,
        0x650a_7354,
        0x766a_0abb,
        0x81c2_c92e,
        0x9272_2c85,
        0xa2bf_e8a1,
        0xa81a_664b,
        0xc24b_8b70,
        0xc76c_51a3,
        0xd192_e819,
        0xd699_0624,
        0xf40e_3585,
        0x106a_a070,
        0x19a4_c116,
        0x1e37_6c08,
        0x2748_774c,
        0x34b0_bcb5,
        0x391c_0cb3,
        0x4ed8_aa4a,
        0x5b9c_ca4f,
        0x682e_6ff3,
        0x748f_82ee,
        0x78a5_636f,
        0x84c8_7814,
        0x8cc7_0208,
        0x90be_fffa,
        0xa450_6ceb,
        0xbef9_a3f7,
        0xc671_78f2,
    ];

    const H0: [u32; 8] = [
        0x6a09_e667,
        0xbb67_ae85,
        0x3c6e_f372,
        0xa54f_f53a,
        0x510e_527f,
        0x9b05_688c,
        0x1f83_d9ab,
        0x5be0_cd19,
    ];

    /// A hash in progress: [`update`](Self::update) it with the data in any number of pieces,
    /// then [`finalize`](Self::finalize) it.
    #[derive(Clone)]
    pub struct Sha256 {
        state: [u32; 8],
        /// The bytes of a block that is not yet whole.
        block: [u8; 64],
        filled: usize,
        /// How many bytes have been hashed.
        length: u64,
    }

    impl Default for Sha256 {
        fn default() -> Self {
            Self::new()
        }
    }

    impl Sha256 {
        /// An empty hash.
        #[must_use]
        pub fn new() -> Self {
            Sha256 {
                state: H0,
                block: [0; 64],
                filled: 0,
                length: 0,
            }
        }

        /// Hash `data` after everything given so far.
        pub fn update(&mut self, data: impl AsRef<[u8]>) {
            let mut data = data.as_ref();
            self.length = self.length.wrapping_add(data.len() as u64);
            if self.filled > 0 {
                let take = (64 - self.filled).min(data.len());
                self.block[self.filled..self.filled + take].copy_from_slice(&data[..take]);
                self.filled += take;
                data = &data[take..];
                if self.filled < 64 {
                    return;
                }
                compress(&mut self.state, &self.block);
                self.filled = 0;
            }
            let (blocks, rest) = data.as_chunks::<64>();
            for block in blocks {
                compress(&mut self.state, block);
            }
            self.block[..rest.len()].copy_from_slice(rest);
            self.filled = rest.len();
        }

        /// The digest of everything given.
        #[must_use]
        pub fn finalize(mut self) -> [u8; 32] {
            // Padding: 0x80, zeroes up to 56 bytes into a block, then the bit length big-endian.
            let bits = self.length.wrapping_mul(8);
            let zeroes = (119 - self.filled) % 64;
            let mut padding = [0u8; 72];
            padding[0] = 0x80;
            padding[1 + zeroes..9 + zeroes].copy_from_slice(&bits.to_be_bytes());
            self.update(&padding[..9 + zeroes]);
            let mut out = [0u8; 32];
            for (bytes, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(self.state) {
                *bytes = word.to_be_bytes();
            }
            out
        }

        /// The digest of `data`, when it is all in hand.
        #[must_use]
        pub fn digest(data: impl AsRef<[u8]>) -> [u8; 32] {
            let mut hash = Sha256::new();
            hash.update(data);
            hash.finalize()
        }
    }

    /// The digest of `data` as lowercase hex: 64 characters, a file name on every file system.
    #[must_use]
    pub fn hex_digest(data: impl AsRef<[u8]>) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut text = String::with_capacity(64);
        for byte in Sha256::digest(data) {
            text.push(HEX[usize::from(byte >> 4)] as char);
            text.push(HEX[usize::from(byte & 15)] as char);
        }
        text
    }

    /// Fold one 64-byte block into `state`.
    fn compress(state: &mut [u32; 8], block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for (word, bytes) in w.iter_mut().zip(block.as_chunks::<4>().0) {
            *word = u32::from_be_bytes(*bytes);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
        for (k, w) in K.iter().zip(w) {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(*k)
                .wrapping_add(w);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (word, add) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *word = word.wrapping_add(add);
        }
    }

    #[cfg(test)]
    mod tests {
        use super::{Sha256, hex_digest};

        /// FIPS 180-4 and NIST CAVP vectors.
        #[test]
        fn known_vectors() {
            assert_eq!(
                hex_digest(b""),
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
            );
            assert_eq!(
                hex_digest(b"abc"),
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
            );
            assert_eq!(
                hex_digest(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
                "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
            );
            assert_eq!(
                hex_digest(b"The quick brown fox jumps over the lazy dog"),
                "d7a8fbb307d7809469ca9abcb0082e4f8d5651e46d3cdb762d02d0bf37c9e592"
            );
            let million_a = vec![b'a'; 1_000_000];
            assert_eq!(
                hex_digest(&million_a),
                "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
            );
        }

        /// The digest does not depend on how the data was cut up, including at every length
        /// around the block and padding boundaries.
        #[test]
        fn pieces_hash_like_the_whole() {
            let data: Vec<u8> = (0..300u32).map(|i| (i * 7 + 3) as u8).collect();
            for len in 0..data.len() {
                let whole = Sha256::digest(&data[..len]);
                for piece in [1, 3, 55, 56, 63, 64, 65, 128] {
                    let mut hash = Sha256::new();
                    for part in data[..len].chunks(piece) {
                        hash.update(part);
                    }
                    assert_eq!(hash.finalize(), whole, "{len} bytes in pieces of {piece}");
                }
            }
        }

        /// A clone carries on from where the original stood.
        #[test]
        fn a_clone_continues_independently() {
            let mut first = Sha256::new();
            first.update(b"abc");
            let mut second = first.clone();
            second.update(b"def");
            assert_eq!(first.finalize(), Sha256::digest(b"abc"));
            assert_eq!(second.finalize(), Sha256::digest(b"abcdef"));
        }
    }
}
