//! UI Automation can focus a control automatically when calling a pattern.
//! Disable that client behavior. A third-party provider can still activate
//! a window, so guard the whole batch and never try to force focus back.
use super::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;

const UNAVAILABLE: &str = "Background operation unavailable. The UI Automation client cannot guarantee automatic focus is disabled. Do not use foreground or global input.";
const CHANGED: &str = "Foreground or target focus changed. Remaining actions stopped. Do not restore focus or use global input.";
const UNSUPPORTED: &str = "Background operation unavailable. This control does not expose the requested UI Automation pattern. Do not activate it or use global input.";

pub(super) fn configure(api: &IUIAutomation) -> Result<Option<IUIAutomation2>> {
    let Ok(client) = api.cast::<IUIAutomation2>() else {
        return Ok(None);
    };
    unsafe {
        client.SetConnectionTimeout(1500)?;
        client.SetTransactionTimeout(2200)?;
        if client.SetAutoSetFocus(false).is_err() || !manual(Some(&client)) {
            return Ok(None);
        }
    }
    Ok(Some(client))
}

pub(super) fn manual(client: Option<&IUIAutomation2>) -> bool {
    client.is_some_and(|client| unsafe { client.AutoSetFocus().is_ok_and(|flag| !flag.as_bool()) })
}

// Report capabilities as part of the existing inspection cache. A live
// pattern and permission check are still required on every action.
const PATTERNS: [(UIA_PROPERTY_ID, &str); 4] = [
    (UIA_IsInvokePatternAvailablePropertyId, "invoke"),
    (UIA_IsTogglePatternAvailablePropertyId, "toggle"),
    (UIA_IsSelectionItemPatternAvailablePropertyId, "select"),
    (UIA_IsValuePatternAvailablePropertyId, "set"),
];

pub(super) fn inspection_cache(
    cache: &IUIAutomationCacheRequest,
) -> Result<IUIAutomationCacheRequest> {
    unsafe {
        let copy = cache.Clone()?;
        for (property, _) in PATTERNS {
            copy.AddProperty(property)?;
        }
        copy.AddProperty(UIA_ValueIsReadOnlyPropertyId)?;
        copy.AddProperty(UIA_HasKeyboardFocusPropertyId)?;
        Ok(copy)
    }
}

pub(super) fn operations(el: &IUIAutomationElement) -> Vec<&'static str> {
    let cached = |property| unsafe {
        el.GetCachedPropertyValue(property)
            .ok()
            .and_then(|v| bool::try_from(&v).ok())
    };
    PATTERNS
        .into_iter()
        .filter_map(|(property, name)| {
            if cached(property) != Some(true)
                || (name == "set" && cached(UIA_ValueIsReadOnlyPropertyId) == Some(true))
            {
                None
            } else {
                Some(name)
            }
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Focus {
    foreground: usize,
    child: usize,
}

impl Focus {
    fn check(self, now: Self) -> Result<()> {
        ensure!(self == now, CHANGED);
        Ok(())
    }

    fn check_input(self, native: usize, focused: bool) -> Result<()> {
        let focused_child = native != 0 && native != self.foreground && native == self.child;
        ensure!(
            !(focused || focused_child),
            "The user has focus in this input. No action taken. Do not change focus."
        );
        Ok(())
    }

    fn snapshot(w: &Target) -> Result<Self> {
        // Only read the identity of the foreground window. Query control
        // focus exclusively for the target, never for an unrelated app.
        unsafe {
            let foreground = GetForegroundWindow() as usize;
            ensure!(
                foreground != 0,
                "Foreground window is changing. Wait before retrying."
            );
            let mut child = 0;
            if foreground == w.hwnd {
                let thread = GetWindowThreadProcessId(w.handle().0, std::ptr::null_mut());
                let mut info = GUITHREADINFO {
                    cbSize: size_of::<GUITHREADINFO>() as u32,
                    ..Default::default()
                };
                ensure!(
                    thread != 0
                        && GetGUIThreadInfo(thread, &mut info) != 0
                        && info.hwndActive as usize == foreground,
                    CHANGED
                );
                ensure!(
                    info.hwndCapture.is_null()
                        && info.flags & (GUI_INMENUMODE | GUI_INMOVESIZE) == 0,
                    "The user is interacting with the target window. Action withheld."
                );
                child = info.hwndFocus as usize;
            }
            Ok(Self { foreground, child })
        }
    }
}

pub(super) struct Guard(Focus);

impl Guard {
    pub(super) fn begin(w: &Target, client: Option<&IUIAutomation2>) -> Result<Self> {
        ensure!(manual(client), UNAVAILABLE);
        let guard = Self(Focus::snapshot(w)?);
        guard.check_window(w)?;
        Ok(guard)
    }

    fn check_window(&self, w: &Target) -> Result<()> {
        unsafe {
            ensure!(
                IsIconic(w.handle().0) == 0 && IsWindowEnabled(w.handle().0) != 0,
                "Background operation unavailable. Window is minimized or blocked. Do not activate or restore it."
            );
        }
        Ok(())
    }

    pub(super) fn unchanged(&self, w: &Target) -> Result<()> {
        self.0.check(Focus::snapshot(w)?)
    }

    pub(super) fn before(
        &self,
        w: &Target,
        client: Option<&IUIAutomation2>,
        e: &IUIAutomationElement,
        op: &Operation<'_>,
    ) -> Result<()> {
        ensure!(manual(client), UNAVAILABLE);
        self.check_window(w)?;
        if self.0.foreground == w.hwnd {
            unsafe {
                let role = e.CachedControlType()?;
                if matches!(op, Operation::Set(_)) || input_role(role) {
                    let native = e.CachedNativeWindowHandle()?.0 as usize;
                    let focused = e
                        .CurrentHasKeyboardFocus()
                        .map_err(|_| {
                            anyhow::anyhow!("Cannot verify the input focus. Action withheld.")
                        })?
                        .as_bool();
                    self.0.check_input(native, focused)?;
                }
            }
        }
        self.unchanged(w)
    }
}

pub(super) fn input_role(role: UIA_CONTROLTYPE_ID) -> bool {
    [
        UIA_EditControlTypeId,
        UIA_DocumentControlTypeId,
        UIA_ComboBoxControlTypeId,
    ]
    .contains(&role)
}

fn unavailable(error: windows::core::Error) -> anyhow::Error {
    match error.code().0 as u32 {
        UIA_E_ELEMENTNOTAVAILABLE => anyhow::anyhow!("Control no longer available. Inspect again."),
        UIA_E_ELEMENTNOTENABLED => anyhow::anyhow!("Disabled control. No action taken."),
        UIA_E_TIMEOUT => anyhow::anyhow!("The target did not respond. No action taken."),
        _ => anyhow::anyhow!(UNSUPPORTED),
    }
}

// Bind only the exact semantic pattern requested, before marking any step as
// dispatched. No input simulation is attempted if a pattern is missing.
pub(super) enum Pattern {
    Invoke(IUIAutomationInvokePattern),
    Toggle(IUIAutomationTogglePattern),
    Select(IUIAutomationSelectionItemPattern),
    Set(IUIAutomationValuePattern, BSTR),
}

impl Pattern {
    pub(super) fn bind(el: &IUIAutomationElement, op: &Operation<'_>) -> Result<Self> {
        unsafe {
            Ok(match op {
                Operation::Invoke => Self::Invoke(
                    el.GetCurrentPatternAs(UIA_InvokePatternId)
                        .map_err(unavailable)?,
                ),
                Operation::Toggle => Self::Toggle(
                    el.GetCurrentPatternAs(UIA_TogglePatternId)
                        .map_err(unavailable)?,
                ),
                Operation::Select => Self::Select(
                    el.GetCurrentPatternAs(UIA_SelectionItemPatternId)
                        .map_err(unavailable)?,
                ),
                Operation::Set(value) => {
                    let p = el
                        .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                        .map_err(unavailable)?;
                    ensure!(
                        !p.CurrentIsReadOnly().map_err(unavailable)?.as_bool(),
                        "Read-only input. No action taken."
                    );
                    Self::Set(p, BSTR::from(*value))
                }
            })
        }
    }

    pub(super) fn send(self) -> Result<()> {
        unsafe {
            match self {
                Self::Invoke(p) => p.Invoke(),
                Self::Toggle(p) => p.Toggle(),
                Self::Select(p) => p.Select(),
                Self::Set(p, text) => p.SetValue(&text),
            }
        }.map_err(|error| anyhow::anyhow!(
            "Background UI Automation failed ({}). Do not activate the window or use global input.",
            error.code()
        ))
    }
}

// A provider may report a COM failure after actually taking the action.
// Check focus even in that case and keep the outcome uncertain for the caller.
pub(super) fn dispatch(
    state: &mut StepState,
    send: impl FnOnce() -> Result<()>,
    check: impl FnOnce() -> Result<()>,
) -> Result<()> {
    *state = StepState::Dispatched;
    let result = send();
    if result.is_ok() {
        *state = StepState::Succeeded;
    }
    check()?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automation_starts_without_automatic_focus_or_stays_read_only() {
        // No window discovery or control access is needed to verify our own
        // in-process UI Automation client.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
            {
                let host = Host::new().unwrap();
                assert!(manual(host.background.as_ref()));
                assert!(!manual(None));
            }
            CoUninitialize();
        }
    }

    #[test]
    fn input_focus_blocks_native_and_virtual_fields_without_locking_the_whole_window() {
        let focus = Focus {
            foreground: 10,
            child: 11,
        };
        assert!(focus.check_input(11, false).is_err());
        assert!(focus.check_input(0, true).is_err());
        assert!(focus.check_input(12, false).is_ok());
        assert!(focus.check_input(10, false).is_ok());
        assert!(focus.check(focus).is_ok());
        assert!(input_role(UIA_EditControlTypeId));
        assert!(input_role(UIA_DocumentControlTypeId));
        assert!(!input_role(UIA_ButtonControlTypeId));
    }

    #[test]
    fn foreground_or_same_window_child_change_stops_before_the_next_step() {
        let baseline = Focus {
            foreground: 11,
            child: 12,
        };
        for changed in [
            Focus {
                foreground: 15,
                child: 0,
            },
            Focus {
                foreground: 11,
                child: 14,
            },
        ] {
            for success in [true, false] {
                let args = json!({"steps":[{"op":"invoke","id":8},{"op":"toggle","id":9}]});
                let (steps, _) = preflight(&args, true, 8, 2).unwrap();
                let mut sent = 0;
                let result = run_steps(&steps, |_, state| {
                    dispatch(
                        state,
                        || {
                            sent += 1;
                            ensure!(success, "Provider failed");
                            Ok(())
                        },
                        || baseline.check(changed),
                    )
                });
                let report: V = serde_json::from_str(&result.unwrap_err().to_string()).unwrap();
                assert_eq!(sent, 1);
                assert_eq!(report["error"], CHANGED);
                assert_eq!(
                    report["stepState"],
                    if success { "completed" } else { "unknown" }
                );
                assert_eq!(report["completed"], usize::from(success));
            }
        }
    }
}
