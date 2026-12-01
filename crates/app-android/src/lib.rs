//! `quasar-android`: the Quasar app for Android.
//!
//! A `cdylib` loaded by `android.app.NativeActivity` (through the
//! `dev.quasar.app.QuasarActivity` subclass, see `java/`). Everything the user
//! sees comes from `quasar-app`, shared with the desktop; this crate only adds
//! what is specific to Android (ADR-0013):
//! - the `android_main` entry point and logging to logcat;
//! - the device identity sealed by an Android Keystore key;
//! - the Wi-Fi multicast lock that mDNS discovery needs.
//!
//! On other targets the crate is empty, so the workspace still builds and
//! tests everywhere.
#![cfg_attr(not(target_os = "android"), forbid(unsafe_code))]

#[cfg(target_os = "android")]
mod android;
