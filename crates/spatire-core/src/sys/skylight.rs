use std::collections::HashMap;
use std::ptr::NonNull;

use objc2_core_foundation::{CFArray, CFRetained, CFString, CFType};
use serde_json::Value;

use super::cf;
use super::private::{SpaceId, private};

/// Raw result of SLSCopyManagedDisplaySpaces: one entry per display, each with its Spaces in
/// Mission Control order, including desktops that hold no windows.
pub fn managed_display_spaces() -> Value {
    let p = private();
    let f = p
        .copy_managed_display_spaces
        .expect("SLSCopyManagedDisplaySpaces is missing");
    let ptr = unsafe { f(p.connection()) };
    let Some(ptr) = std::ptr::NonNull::new(ptr.cast_mut()) else {
        return Value::Null;
    };
    let array: CFRetained<CFArray> = unsafe { CFRetained::from_raw(ptr) };
    cf::to_json(array.as_ref())
}

/// Spaces each window belongs to. Mask 0x7 covers current, other and fullscreen Spaces.
pub fn spaces_for_window(window_id: u32) -> Vec<SpaceId> {
    let p = private();
    let f = p
        .copy_spaces_for_windows
        .expect("SLSCopySpacesForWindows is missing");
    let windows = cf::number_array(&[i64::from(window_id)]);
    let ptr = unsafe { f(p.connection(), 0x7, windows.as_opaque()) };
    let Some(ptr) = std::ptr::NonNull::new(ptr.cast_mut()) else {
        return Vec::new();
    };
    let array: CFRetained<CFArray> = unsafe { CFRetained::from_raw(ptr) };
    match cf::to_json(array.as_ref()) {
        Value::Array(items) => items.iter().filter_map(Value::as_u64).collect(),
        _ => Vec::new(),
    }
}

/// The window server's tags and attributes of each window, by window id; None when the functions
/// are missing. Their bits are undocumented; what is known of them is where they are used.
pub fn window_flags(window_ids: &[u32]) -> Option<HashMap<u32, WindowFlags>> {
    let p = private();
    let (
        Some(query),
        Some(copy_windows),
        Some(advance),
        Some(window_id),
        Some(tags),
        Some(attributes),
    ) = (
        p.window_query_windows,
        p.window_query_result_copy_windows,
        p.window_iterator_advance,
        p.window_iterator_get_window_id,
        p.window_iterator_get_tags,
        p.window_iterator_get_attributes,
    )
    else {
        return None;
    };
    let ids: Vec<i64> = window_ids.iter().map(|id| i64::from(*id)).collect();
    let array = cf::number_array(&ids);
    // The count bounds how many windows the query answers (measured: 0 answers only some).
    let query_ref = NonNull::new(
        unsafe { query(p.connection(), array.as_opaque(), ids.len() as i32) }.cast_mut(),
    )?;
    let query_ref: CFRetained<CFType> = unsafe { CFRetained::from_raw(query_ref.cast()) };
    let iterator =
        NonNull::new(unsafe { copy_windows((&*query_ref as *const CFType).cast()) }.cast_mut())?;
    let iterator: CFRetained<CFType> = unsafe { CFRetained::from_raw(iterator.cast()) };
    let it: *const std::ffi::c_void = (&*iterator as *const CFType).cast();
    let mut result = HashMap::new();
    while unsafe { advance(it) } {
        result.insert(
            unsafe { window_id(it) },
            WindowFlags {
                tags: unsafe { tags(it) },
                attributes: unsafe { attributes(it) },
            },
        );
    }
    Some(result)
}

#[derive(Debug, Clone, Copy)]
pub struct WindowFlags {
    pub tags: u64,
    pub attributes: u64,
}

pub fn current_space(display: &str) -> SpaceId {
    let p = private();
    let f = p
        .managed_display_get_current_space
        .expect("SLSManagedDisplayGetCurrentSpace is missing");
    let display = CFString::from_str(display);
    unsafe { f(p.connection(), &*display) }
}

pub fn space_type(space: SpaceId) -> Option<i32> {
    let p = private();
    p.space_get_type
        .map(|f| unsafe { f(p.connection(), space) })
}

pub fn display_for_space(space: SpaceId) -> Option<String> {
    let p = private();
    let f = p.copy_managed_display_for_space?;
    let ptr = unsafe { f(p.connection(), space) };
    let ptr = std::ptr::NonNull::new(ptr.cast_mut())?;
    let s: CFRetained<CFString> = unsafe { CFRetained::from_raw(ptr) };
    Some(s.to_string())
}

#[derive(Debug, Clone)]
pub struct SpaceEntry {
    pub id: SpaceId,
    pub uuid: String,
    /// 0 = user desktop, 4 = fullscreen app; other values are system Spaces.
    pub kind: i64,
}

#[derive(Debug, Clone)]
pub struct DisplayEntry {
    pub display: String,
    pub current: SpaceId,
    /// Mission Control order, left to right.
    pub spaces: Vec<SpaceEntry>,
}

pub fn displays() -> Vec<DisplayEntry> {
    let Value::Array(items) = managed_display_spaces() else {
        return Vec::new();
    };
    items
        .iter()
        .map(|d| DisplayEntry {
            display: d["Display Identifier"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            current: d["Current Space"]["ManagedSpaceID"]
                .as_u64()
                .unwrap_or_default(),
            spaces: d["Spaces"]
                .as_array()
                .map(|spaces| {
                    spaces
                        .iter()
                        .map(|s| SpaceEntry {
                            id: s["ManagedSpaceID"].as_u64().unwrap_or_default(),
                            uuid: s["uuid"].as_str().unwrap_or_default().to_owned(),
                            kind: s["type"].as_i64().unwrap_or_default(),
                        })
                        .collect()
                })
                .unwrap_or_default(),
        })
        .collect()
}

/// The display holding `space` and the space's 1-based position among that display's Spaces.
pub fn locate(space: SpaceId) -> Option<(DisplayEntry, usize)> {
    displays().into_iter().find_map(|d| {
        let index = d.spaces.iter().position(|s| s.id == space)?;
        Some((d, index + 1))
    })
}

/// The N of "Switch to Desktop N" for `space`: its position among user desktops, counted across
/// displays in the window server's display order (fullscreen Spaces are not numbered).
pub fn desktop_number(space: SpaceId) -> Option<usize> {
    displays()
        .iter()
        .flat_map(|d| d.spaces.iter())
        .filter(|s| s.kind == 0)
        .position(|s| s.id == space)
        .map(|i| i + 1)
}

/// The Space each display is showing.
pub fn visible_spaces() -> Vec<SpaceId> {
    displays().iter().map(|d| d.current).collect()
}

/// CGDirectDisplayID of the display the window server names `uuid`, as Mission Control's
/// "mc.display" groups carry it in AXDisplayID.
pub fn display_id_for_uuid(uuid: &str) -> Option<u32> {
    type CreateUuid = unsafe extern "C" fn(u32) -> *const objc2_core_foundation::CFUUID;
    let create: CreateUuid = super::private::symbol(c"CGDisplayCreateUUIDFromDisplayID")?;
    let mut ids = [0u32; 16];
    let mut count = 0u32;
    let err = unsafe {
        objc2_core_graphics::CGGetActiveDisplayList(ids.len() as u32, ids.as_mut_ptr(), &mut count)
    };
    if err != objc2_core_graphics::CGError::Success {
        return None;
    }
    ids[..count as usize].iter().copied().find(|&id| {
        let ptr = unsafe { create(id) };
        let Some(ptr) = std::ptr::NonNull::new(ptr.cast_mut()) else {
            return false;
        };
        let uuid_ref: CFRetained<objc2_core_foundation::CFUUID> =
            unsafe { CFRetained::from_raw(ptr) };
        objc2_core_foundation::CFUUID::new_string(None, Some(&uuid_ref))
            .is_some_and(|s| s.to_string().eq_ignore_ascii_case(uuid))
    })
}
