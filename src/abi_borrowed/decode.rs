//! Dispatch ordinary ASCII Go struct fields without formatting a whole object.
use super::{BorrowedValue, corrupt, finish, usage};
use crate::abi::pls_error;
use crate::abi_views::PlsmSelector;
use crate::core::error::Error;
use crate::core::lite3::sys;
use crate::view::ValueRef;
use std::collections::HashMap;

struct Node {
    object: bool,
    children: HashMap<Vec<u8>, usize>,
}
pub struct GoDecoder {
    nodes: Vec<Node>,
}
impl GoDecoder {
    fn new(paths: &[Vec<String>], objects: &[u8]) -> Result<Self, Error> {
        if paths.is_empty()
            || !paths[0].is_empty()
            || objects.len() != paths.len()
            || objects[0] != 1
        {
            return Err(usage());
        }
        let mut nodes = objects
            .iter()
            .map(|&object| Node {
                object: object != 0,
                children: HashMap::new(),
            })
            .collect::<Vec<_>>();
        for (index, path) in paths.iter().enumerate().skip(1) {
            let (key, prefix) = path.split_last().ok_or_else(usage)?;
            if !key.is_ascii() {
                return Err(usage());
            }
            let parent = paths[..index]
                .iter()
                .position(|p| p == prefix)
                .ok_or_else(usage)?;
            if !nodes[parent].object
                || nodes[parent]
                    .children
                    .insert(key.as_bytes().to_ascii_lowercase(), index)
                    .is_some()
            {
                return Err(usage());
            }
        }
        Ok(Self { nodes })
    }
    fn visit_text(
        &self,
        value: ValueRef<'_>,
        plan: usize,
        slots: &mut [BorrowedValue],
    ) -> Result<bool, Error> {
        let kind = value.kind();
        let span = value.span();
        slots[plan] = BorrowedValue {
            kind: match kind {
                sys::LITE3_TYPE_STRING => 5,
                sys::LITE3_TYPE_BYTES => 6,
                kind => u32::from(kind) + 1,
            },
            integer: value.integer().unwrap_or_default(),
            real: value.real().unwrap_or_default(),
            len: span.map_or(0, <[u8]>::len),
            text: span.map_or(std::ptr::null(), <[u8]>::as_ptr),
            ..BorrowedValue::default()
        };
        if !self.nodes[plan].object || kind != sys::LITE3_TYPE_OBJECT {
            return Ok(true);
        }
        let mut lower = [0u8; 256];
        let children = &self.nodes[plan].children;
        for entry in value.iter()? {
            let (key, child) = entry?;
            let key = key.ok_or_else(corrupt)?.as_bytes();
            let target = if key.len() <= lower.len() {
                for (i, &byte) in key.iter().enumerate() {
                    if !byte.is_ascii() {
                        return Ok(false);
                    }
                    lower[i] = byte.to_ascii_lowercase();
                }
                children.get(&lower[..key.len()]).copied()
            } else {
                if !key.is_ascii() {
                    return Ok(false);
                }
                children
                    .iter()
                    .find_map(|(name, &index)| name.eq_ignore_ascii_case(key).then_some(index))
            };
            if let Some(target) = target {
                // Distinct Go case aliases can change partial-update semantics.
                if slots[target].kind != 0 || !self.visit_text(child, target, slots)? {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pls_go_decoder_new(
    selector: *const PlsmSelector,
    objects: *const u8,
    count: usize,
    out: *mut *mut GoDecoder,
    error: *mut *mut pls_error,
) -> i32 {
    finish(
        (|| {
            let selector = unsafe { selector.as_ref() }.ok_or_else(usage)?;
            if out.is_null() || objects.is_null() || count != selector.paths.len() {
                return Err(usage());
            }
            let objects = unsafe { std::slice::from_raw_parts(objects, count) };
            let decoder = GoDecoder::new(&selector.paths, objects)?;
            unsafe {
                *out = Box::into_raw(Box::new(decoder));
            }
            Ok(())
        })(),
        error,
    )
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pls_go_decoder_free(decoder: *mut GoDecoder) {
    if !decoder.is_null() {
        drop(unsafe { Box::from_raw(decoder) });
    }
}
/// 1 requests the standard JSON path; it is a capability result, not an error.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pls_go_decode_text_fields(
    owner: *const crate::abi_views::pls_message_view,
    root: usize,
    decoder: *const GoDecoder,
    slots: *mut BorrowedValue,
    capacity: usize,
    error: *mut *mut pls_error,
) -> i32 {
    let result = (|| {
        let owner = unsafe { crate::abi_views::owner_view(owner) }.ok_or_else(usage)?;
        let decoder = unsafe { decoder.as_ref() }.ok_or_else(usage)?;
        if !owner.is_text_backed() || slots.is_null() || capacity < decoder.nodes.len() {
            return Err(usage());
        }
        let slots = unsafe { std::slice::from_raw_parts_mut(slots, decoder.nodes.len()) };
        slots.fill(BorrowedValue::default());
        // As with the other view entry points, root belongs to this live owner.
        decoder.visit_text(unsafe { owner.value_at(root) }, 0, slots)
    })();
    match result {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(err) => crate::abi::fail(error, err),
    }
}
