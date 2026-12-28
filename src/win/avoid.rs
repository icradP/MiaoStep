// SPDX-License-Identifier: AGPL-3.0-only
//! UI Automation belongs to the background hit-test thread. No interface
//! pointers, element names or values ever cross to the animation thread.
use crate::desktop::{avoid::Scan, layout::DisplayRect};
use windows::Win32::{
    Foundation::POINT,
    System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    },
    UI::Accessibility::*,
};

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: created only after successful initialization on this thread.
        unsafe { CoUninitialize() }
    }
}

fn client() -> Option<(IUIAutomation, Apartment)> {
    // SAFETY: the scanner owns this worker thread. The COM interface
    // drops before the apartment, including on worker shutdown.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
        let apartment = Apartment;
        let ui = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        Some((ui, apartment))
    }
}

pub(super) fn scan(query: &mut Scan<'_>) {
    thread_local! { static CLIENT: Option<(IUIAutomation, Apartment)> = client(); }
    CLIENT.with(|api| {
        let Some((ui, _)) = api else { return };
        query.sample(|p, scale| {
            let at = POINT {
                x: (p.x * scale).round() as i32,
                y: (p.y * scale).round() as i32,
            };
            // SAFETY: all calls and releases use this thread's initialized MTA.
            unsafe {
                let el = ui.ElementFromPoint(at).ok()?;
                let kind = el.CurrentControlType().ok()?;
                let control = [
                    UIA_TextControlTypeId,
                    UIA_EditControlTypeId,
                    UIA_HyperlinkControlTypeId,
                    UIA_ButtonControlTypeId,
                    UIA_RadioButtonControlTypeId,
                    UIA_CheckBoxControlTypeId,
                    UIA_SplitButtonControlTypeId,
                    UIA_MenuItemControlTypeId,
                    UIA_ComboBoxControlTypeId,
                    UIA_TabItemControlTypeId,
                    UIA_ListItemControlTypeId,
                    UIA_TreeItemControlTypeId,
                ]
                .contains(&kind);
                if !control
                    && !([UIA_CustomControlTypeId, UIA_GroupControlTypeId].contains(&kind)
                        && el
                            .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                            .is_ok())
                {
                    return None;
                }
                let r = el.CurrentBoundingRectangle().ok()?;
                Some(DisplayRect {
                    left: r.left as f32 / scale,
                    top: r.top as f32 / scale,
                    right: r.right as f32 / scale,
                    bottom: r.bottom as f32 / scale,
                })
            }
        });
    });
}
