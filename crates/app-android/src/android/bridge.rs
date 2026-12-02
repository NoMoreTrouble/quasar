//! Calls into `dev.quasar.app.QuasarActivity` (see `java/`) through JNI: the
//! Android Keystore, the device name and the Wi-Fi multicast lock have no NDK
//! API. Each call attaches the current thread to the VM if needed; Java
//! exceptions come back as errors.

use jni::objects::{JByteArray, JObject, JString};
use jni::strings::JNIStr;
use jni::sys::jobject;
use jni::{Env, JValue, JavaVM, jni_sig, jni_str};
use quasar_security::store::Sealer;
use slint::android::AndroidApp;
use zeroize::Zeroizing;

/// Handle on the running activity.
pub(super) struct Bridge {
    app: AndroidApp,
}

impl Bridge {
    pub(super) fn new(app: &AndroidApp) -> Self {
        Self { app: app.clone() }
    }

    /// Runs `f` with a JNI environment and the activity object.
    fn with_activity<T>(
        &self,
        f: impl FnOnce(&mut Env<'_>, &JObject<'_>) -> jni::errors::Result<T>,
    ) -> Result<T, String> {
        let vm = JavaVM::singleton().unwrap_or_else(|_| {
            // SAFETY: `vm_as_ptr` is the process's valid `JavaVM` pointer, as
            // documented by android-activity; `from_raw` only stores it.
            #[allow(unsafe_code)]
            unsafe {
                JavaVM::from_raw(self.app.vm_as_ptr().cast())
            }
        });
        vm.attach_current_thread(|env| {
            let raw = self.app.activity_as_ptr() as jobject;
            // SAFETY: android-activity keeps this (unowned) reference to the
            // activity valid while the app runs; `as_cast_raw` neither takes
            // ownership nor deletes it, and checks the type at run time.
            #[allow(unsafe_code)]
            let activity = unsafe { env.as_cast_raw::<JObject<'_>>(&raw)? };
            f(env, &activity)
        })
        .map_err(|e: jni::errors::Error| e.to_string())
    }

    /// Calls a `byte[] name(byte[])` method of the activity.
    fn bytes_to_bytes(&self, name: &JNIStr, input: &[u8]) -> Result<Vec<u8>, String> {
        self.with_activity(|env, activity| {
            let arg = env.byte_array_from_slice(input)?;
            let out = env
                .call_method(activity, name, jni_sig!("([B)[B"), &[JValue::Object(&arg)])?
                .l()?;
            let out = env.cast_local::<JByteArray<'_>>(out)?;
            env.convert_byte_array(&out)
        })
    }

    /// Where the identity wrapping key lives ("strongbox", "tee", "software").
    pub(super) fn key_security_level(&self) -> String {
        self.with_activity(|env, activity| {
            let s = env
                .call_method(
                    activity,
                    jni_str!("keySecurityLevel"),
                    jni_sig!("()Ljava/lang/String;"),
                    &[],
                )?
                .l()?;
            env.cast_local::<JString<'_>>(s)?.try_to_string(env)
        })
        .unwrap_or_else(|e| format!("unknown ({e})"))
    }

    /// Manufacturer and model, e.g. "Google Pixel 8".
    pub(super) fn device_name(&self) -> String {
        self.with_activity(|env, activity| {
            let s = env
                .call_method(
                    activity,
                    jni_str!("deviceName"),
                    jni_sig!("()Ljava/lang/String;"),
                    &[],
                )?
                .l()?;
            env.cast_local::<JString<'_>>(s)?.try_to_string(env)
        })
        .unwrap_or_else(|_| "Android".to_owned())
    }

    /// Acquires or releases the Wi-Fi multicast lock.
    pub(super) fn set_multicast(&self, on: bool) -> Result<(), String> {
        self.with_activity(|env, activity| {
            env.call_method(
                activity,
                jni_str!("setMulticast"),
                jni_sig!("(Z)V"),
                &[JValue::Bool(on.into())],
            )
            .map(|_| ())
        })
    }
}

impl Sealer for Bridge {
    fn seal(&self, plain: &[u8]) -> Result<Vec<u8>, String> {
        self.bytes_to_bytes(jni_str!("sealSecret"), plain)
    }

    fn open(&self, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
        // The Java side cannot zeroize its copy; ours is wiped on drop.
        self.bytes_to_bytes(jni_str!("openSecret"), sealed)
            .map(Zeroizing::new)
    }
}
