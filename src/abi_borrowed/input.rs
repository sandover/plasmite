//! Pinned Go inputs borrow text and sealed source snapshots for one native call.
//! Mutable byte and JSON results must be private value-at-visit snapshots.
use super::{Reader, corrupt};
use crate::abi::{borrow_pool, fail, pls_error, pls_pool};
use crate::abi_views::{pls_message_view, publish};
use crate::core::error::{Error, ErrorKind};
use crate::core::lite3::{Lite3DocRef, ParsedJson, sys};
use crate::view::{CodecError, JsonWriter, MessageView, ValueRef, ValueWriter};

#[repr(C)]
pub struct Span {
    data: *const u8,
    len: usize,
}
#[repr(C)]
pub struct Node {
    parent: usize,
    kind: u32,
    flags: u32,
    integer: i64,
    real: f64,
    key: Span,
    text: Span,
}
fn usage(message: &str) -> Error {
    Error::new(ErrorKind::Usage).with_message(message)
}
unsafe fn slice<'a, T>(data: *const T, len: usize) -> Result<&'a [T], Error> {
    if len == 0 {
        return Ok(&[]);
    }
    if data.is_null() || len > isize::MAX as usize / size_of::<T>() {
        return Err(usage("invalid native input span"));
    }
    Ok(unsafe { std::slice::from_raw_parts(data, len) })
}
unsafe fn span<'a>(value: &Span) -> Result<&'a [u8], Error> {
    unsafe { slice(value.data, value.len) }
}
unsafe fn text<'a>(value: &Span) -> Result<&'a str, Error> {
    std::str::from_utf8(unsafe { span(value) }?).map_err(|_| usage("input text is not UTF-8"))
}
unsafe fn tags<'a>(values: &[Span]) -> Result<Vec<&'a str>, Error> {
    values.iter().map(|value| unsafe { text(value) }).collect()
}

fn find_text_node(value: ValueRef<'_>, offset: usize) -> Result<Option<ValueRef<'_>>, Error> {
    if value.offset() == offset {
        return Ok(Some(value));
    }
    if matches!(value.kind(), sys::LITE3_TYPE_OBJECT | sys::LITE3_TYPE_ARRAY) {
        for entry in value.iter()? {
            if let Some(found) = find_text_node(entry?.1, offset)? {
                return Ok(Some(found));
            }
        }
    }
    Ok(None)
}

unsafe fn copy_text_node(
    builder: &mut JsonWriter,
    parent: usize,
    key: Option<&str>,
    node: &Node,
    depth: usize,
) -> Result<(), Error> {
    let body = unsafe { span(&node.text) }?;
    let view = MessageView::from_text_body(body.to_vec(), 0, 0, 0)?;
    let offset = usize::try_from(node.integer).map_err(|_| usage("invalid source node"))?;
    let value = find_text_node(view.root(), offset)?.ok_or_else(|| usage("invalid source node"))?;
    crate::view::copy_serialized(builder, parent, key, &value, depth)
}
fn cursor(reader: &Reader<'_>, offset: usize) -> Result<[u64; 32], Error> {
    let mut state = [0u64; 32];
    if unsafe {
        sys::plasmite_lite3_cursor_init(
            reader.doc.bytes().as_ptr(),
            reader.doc.bytes().len(),
            offset,
            state.as_mut_ptr().cast(),
            size_of_val(&state),
        )
    } < 0
    {
        return Err(corrupt());
    }
    Ok(state)
}
fn next(reader: &Reader<'_>, state: &mut [u64; 32]) -> Result<Option<sys::Entry>, Error> {
    let mut entry = sys::Entry::default();
    let mut hash = 0;
    match unsafe {
        sys::plasmite_lite3_cursor_next(
            reader.doc.bytes().as_ptr(),
            reader.doc.bytes().len(),
            state.as_mut_ptr().cast(),
            &mut entry,
            &mut hash,
        )
    } {
        n if n < 0 => Err(corrupt()),
        0 => Ok(None),
        _ => Ok(Some(entry)),
    }
}
fn entry_key(entry: &sys::Entry) -> Option<&str> {
    (!entry.key.is_null()).then(|| unsafe {
        std::str::from_utf8_unchecked(std::slice::from_raw_parts(entry.key.cast(), entry.key_len))
    })
}
fn copy_children(
    builder: &mut JsonWriter,
    parent: usize,
    reader: &Reader<'_>,
    source: usize,
    depth: usize,
) -> Result<(), Error> {
    let mut state = cursor(reader, source)?;
    while let Some(entry) = next(reader, &mut state)? {
        copy_source(
            builder,
            parent,
            entry_key(&entry),
            reader,
            entry.offset,
            depth,
        )?
    }
    Ok(())
}
fn copy_source(
    builder: &mut JsonWriter,
    parent: usize,
    key: Option<&str>,
    reader: &Reader<'_>,
    source: usize,
    depth: usize,
) -> Result<(), Error> {
    let node = reader.node(source)?;
    let container = matches!(node.kind, sys::LITE3_TYPE_OBJECT | sys::LITE3_TYPE_ARRAY);
    if container && depth >= 32 {
        return Err(usage("container nesting exceeds limit"));
    }
    // Source bytes already passed whole-message validation and remain immutable.
    if container {
        let target = builder
            .open(parent, key, node.kind == sys::LITE3_TYPE_ARRAY)
            .map_err(CodecError::usage)?;
        copy_children(builder, target, reader, source, depth + 1)?;
        builder.close(target).map_err(CodecError::usage)?;
    } else {
        builder
            .write_scalar(parent, key, node)
            .map_err(CodecError::usage)?;
    }
    Ok(())
}
unsafe fn source_reader<'a>(value: &Span) -> Result<Reader<'a>, Error> {
    let input = unsafe { super::bytes(value.data, value.len) }?;
    Ok(Reader {
        doc: Lite3DocRef::new(input),
        duplicates: &[],
    })
}
// Native-endian pinned spans live only through this synchronous Go call.
// The collector snapshots mutable input before any later user hook can run.
fn packed_scalars(
    builder: &mut JsonWriter,
    parent: usize,
    key: Option<&str>,
    node: &Node,
    depth: usize,
) -> Result<(), Error> {
    if depth >= 32 {
        return Err(usage("container nesting exceeds limit"));
    }
    let bytes = unsafe { span(&node.text) }?;
    let width = if node.kind == 13 { 1 } else { 8 };
    if !bytes.len().is_multiple_of(width) {
        return Err(usage("invalid packed scalar span"));
    }
    let array = builder.open(parent, key, true).map_err(CodecError::usage)?;
    for scalar in bytes.chunks_exact(width) {
        let mut value = sys::ValueView::default();
        match node.kind {
            11 => {
                value.kind = sys::LITE3_TYPE_I64;
                value.integer = i64::from_ne_bytes(scalar.try_into().unwrap());
            }
            12 => {
                value.kind = sys::LITE3_TYPE_F64;
                value.real = f64::from_ne_bytes(scalar.try_into().unwrap());
                if !value.real.is_finite() {
                    return Err(usage("number must be finite"));
                }
            }
            13 => {
                if scalar[0] > 1 {
                    return Err(usage("invalid packed boolean"));
                }
                value.kind = sys::LITE3_TYPE_BOOL;
                value.integer = scalar[0] as i64;
            }
            _ => unreachable!(),
        }
        builder
            .write_scalar(array, None, value)
            .map_err(CodecError::usage)?;
    }
    builder.close(array).map_err(CodecError::usage)
}

fn input_root(nodes: &[Node]) -> Result<&Node, Error> {
    let root = nodes.first().ok_or_else(|| usage("data must be object"))?;
    if root.parent != usize::MAX || root.flags >> 8 != 1 {
        return Err(usage("invalid native root"));
    }
    Ok(root)
}

fn input_path(nodes: &[Node], mut index: usize) -> Result<String, Error> {
    let mut segments = Vec::new();
    while index != 0 {
        let node = &nodes[index];
        let segment = if node.flags & 1 != 0 {
            unsafe { text(&node.key) }?.to_owned()
        } else {
            nodes[1..index]
                .iter()
                .filter(|sibling| sibling.parent == node.parent)
                .count()
                .to_string()
        };
        segments.push(segment);
        index = node.parent;
    }
    let mut path = "/data".to_owned();
    for segment in segments.iter().rev() {
        crate::api::feed_numbers::push_segment(&mut path, segment);
    }
    Ok(path)
}

unsafe fn build(nodes: &[Node], tag_spans: &[Span]) -> Result<MessageView, Error> {
    let root = input_root(nodes)?;
    let tags = unsafe { tags(tag_spans) }?;
    if root.kind == 9 {
        if nodes.len() != 1 {
            return Err(usage("invalid JSON root children"));
        }
        return MessageView::from_text_json(unsafe { span(&root.text) }?, &tags, None);
    }
    let mut builder = JsonWriter::default();
    if root.kind == 14 {
        if nodes.len() != 1 {
            return Err(usage("invalid source root children"));
        }
        unsafe { copy_text_node(&mut builder, 0, Some("data"), root, 1) }?;
        return builder.finish(&tags, None);
    }
    let data = builder
        .open(0, Some("data"), false)
        .map_err(CodecError::usage)?;
    if root.kind == 10 {
        if nodes.len() != 1 {
            return Err(usage("invalid source root children"));
        }
        let reader = unsafe { source_reader(&root.text) }?;
        let offset = usize::try_from(root.integer).map_err(|_| usage("invalid source node"))?;
        if reader.node(offset)?.kind != sys::LITE3_TYPE_OBJECT {
            return Err(usage("data must be object"));
        }
        copy_children(&mut builder, data, &reader, offset, 2)?;
        builder.close(data).map_err(CodecError::usage)?;
    } else {
        if root.kind != 7 {
            return Err(usage("data must be object"));
        }
        let mut ancestors = vec![0];
        for (index, node) in nodes.iter().enumerate().skip(1) {
            if node.parent >= index || !matches!(nodes[node.parent].kind, 7 | 8) {
                return Err(usage("invalid native parent"));
            }
            let depth = (node.flags >> 8) as usize;
            if depth != (nodes[node.parent].flags >> 8) as usize + 1 {
                return Err(usage("invalid native depth"));
            }
            let keyed = node.flags & 1 != 0;
            if keyed != (nodes[node.parent].kind == 7) {
                return Err(usage("invalid native key"));
            }
            let key = if keyed {
                Some(unsafe { text(&node.key) }?)
            } else {
                None
            };
            while ancestors.len() >= depth {
                builder.close(ancestors.len()).map_err(CodecError::usage)?;
                ancestors.pop();
            }
            if ancestors.last() != Some(&node.parent) {
                return Err(usage(
                    "native descriptors must visit children before siblings",
                ));
            }
            let parent = ancestors.len();
            if node.kind == 9 {
                let json = unsafe { span(&node.text) }?;
                crate::api::feed_numbers::check_at(json, || input_path(nodes, index))?;
                let parsed = ParsedJson::parse_view(json)?;
                crate::view::copy_serialized(&mut builder, parent, key, &parsed.value(), depth)?;
                continue;
            }
            if node.kind == 10 {
                let reader = unsafe { source_reader(&node.text) }?;
                let source =
                    usize::try_from(node.integer).map_err(|_| usage("invalid source node"))?;
                copy_source(&mut builder, parent, key, &reader, source, depth)?;
                continue;
            }
            if node.kind == 14 {
                unsafe { copy_text_node(&mut builder, parent, key, node, depth) }?;
                continue;
            }
            if matches!(node.kind, 11..=13) {
                packed_scalars(&mut builder, parent, key, node, depth)?;
                continue;
            }
            let kind = match node.kind {
                1 => sys::LITE3_TYPE_NULL,
                2 => sys::LITE3_TYPE_BOOL,
                3 => sys::LITE3_TYPE_I64,
                4 => sys::LITE3_TYPE_F64,
                5 => sys::LITE3_TYPE_STRING,
                6 => sys::LITE3_TYPE_BYTES,
                7 => sys::LITE3_TYPE_OBJECT,
                8 => sys::LITE3_TYPE_ARRAY,
                _ => return Err(usage("invalid native input kind")),
            };
            if matches!(kind, sys::LITE3_TYPE_OBJECT | sys::LITE3_TYPE_ARRAY) && depth >= 32 {
                return Err(usage("container nesting exceeds limit"));
            }
            if kind == sys::LITE3_TYPE_F64 && !node.real.is_finite() {
                return Err(usage("number must be finite"));
            }
            let bytes = if kind == sys::LITE3_TYPE_STRING {
                unsafe { text(&node.text) }?.as_bytes()
            } else if kind == sys::LITE3_TYPE_BYTES {
                unsafe { span(&node.text) }?
            } else {
                &[]
            };
            if matches!(kind, sys::LITE3_TYPE_OBJECT | sys::LITE3_TYPE_ARRAY) {
                builder
                    .open(parent, key, kind == sys::LITE3_TYPE_ARRAY)
                    .map_err(CodecError::usage)?;
                ancestors.push(index);
            } else {
                builder
                    .write_scalar(
                        parent,
                        key,
                        sys::ValueView {
                            kind,
                            integer: node.integer,
                            real: node.real,
                            text: bytes.as_ptr().cast(),
                            text_len: bytes.len(),
                        },
                    )
                    .map_err(CodecError::usage)?;
            }
        }
        for parent in (1..=ancestors.len()).rev() {
            builder.close(parent).map_err(CodecError::usage)?;
        }
    }
    builder.finish(&tags, None)
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pls_go_append_nodes(
    pool: *mut pls_pool,
    nodes: *const Node,
    count: usize,
    tag_spans: *const Span,
    tag_count: usize,
    durability: u32,
    out: *mut *const pls_message_view,
    error: *mut *mut pls_error,
) -> i32 {
    if out.is_null() {
        return fail(error, usage("null append result"));
    }
    let mut pool = if pool.is_null() {
        None
    } else {
        match borrow_pool(pool, error) {
            Ok(pool) => Some(pool),
            Err(code) => return code,
        }
    };
    super::finish(
        (|| {
            let durability = match durability {
                0 => crate::api::Durability::Fast,
                1 => crate::api::Durability::Flush,
                _ => return Err(usage("invalid durability")),
            };
            let nodes = unsafe { slice(nodes, count)? };
            let tag_spans = unsafe { slice(tag_spans, tag_count)? };
            if let Some(pool) = pool.as_mut()
                && pool.pool.stores_plaintext()
            {
                let root = input_root(nodes)?;
                if root.kind == 9 {
                    if nodes.len() != 1 {
                        return Err(usage("invalid JSON root children"));
                    }
                    let payload = unsafe { span(&root.text) }?;
                    let tags = unsafe { tags(tag_spans) }?;
                    return publish(
                        pool.pool.feed_prepared_json(payload, &tags, durability)?,
                        out,
                    );
                }
            }
            let view = unsafe { build(nodes, tag_spans) }?;
            let view = match pool {
                Some(pool) => pool.pool.feed_prepared_view(view, durability)?,
                None => view,
            };
            publish(view, out)
        })(),
        error,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn text_span(text: &str) -> Span {
        Span {
            data: text.as_ptr(),
            len: text.len(),
        }
    }
    fn empty_span() -> Span {
        Span {
            data: std::ptr::null(),
            len: 0,
        }
    }
    fn root() -> Node {
        Node {
            parent: usize::MAX,
            kind: 7,
            flags: 1 << 8,
            integer: 0,
            real: 0.0,
            key: empty_span(),
            text: empty_span(),
        }
    }
    #[test]
    fn pinned_input_proves_scalar_text_and_parent_depth() {
        let mut nodes = [
            root(),
            Node {
                parent: 0,
                kind: 4,
                flags: (2 << 8) | 1,
                integer: 0,
                real: 1e20,
                key: text_span("value"),
                text: empty_span(),
            },
        ];
        let view = unsafe { build(&nodes, &[]) }.unwrap();
        assert_eq!(
            view.data().get("value").unwrap().unwrap().real(),
            Some(1e20)
        );
        nodes[1].flags = (3 << 8) | 1;
        assert!(unsafe { build(&nodes, &[]) }.is_err());
        nodes[1].flags = (2 << 8) | 1;
        nodes[1].real = f64::INFINITY;
        assert!(unsafe { build(&nodes, &[]) }.is_err());
        nodes[1].real = 0.0;
        nodes[1].kind = 5;
        nodes[1].text = Span {
            data: b"\xff".as_ptr(),
            len: 1,
        };
        assert!(unsafe { build(&nodes, &[]) }.is_err());
        nodes[1].text = text_span("a\0b");
        assert!(unsafe { build(&nodes, &[]) }.is_ok());
        nodes[1].key = text_span("bad\0key");
        assert!(unsafe { build(&nodes, &[]) }.is_err());
    }
    #[test]
    fn packed_arrays_keep_exact_scalars_and_reject_invalid_spans() {
        let integers = [i64::MIN.to_ne_bytes(), i64::MAX.to_ne_bytes()].concat();
        let mut nodes = [
            root(),
            Node {
                parent: 0,
                kind: 11,
                flags: (2 << 8) | 1,
                integer: 0,
                real: 0.0,
                key: text_span("values"),
                text: Span {
                    data: integers.as_ptr(),
                    len: integers.len(),
                },
            },
        ];
        let view = unsafe { build(&nodes, &[]) }.unwrap();
        let values = view.data().get("values").unwrap().unwrap();
        assert_eq!(values.index(0).unwrap().unwrap().integer(), Some(i64::MIN));
        assert_eq!(values.index(1).unwrap().unwrap().integer(), Some(i64::MAX));
        nodes[1].text.len -= 1;
        assert!(unsafe { build(&nodes, &[]) }.is_err());
        nodes[1].kind = 12;
        let invalid = f64::INFINITY.to_ne_bytes();
        nodes[1].text = Span {
            data: invalid.as_ptr(),
            len: 8,
        };
        assert!(unsafe { build(&nodes, &[]) }.is_err());
        nodes[1].kind = 13;
        let invalid_boolean = [2u8];
        nodes[1].text = Span {
            data: invalid_boolean.as_ptr(),
            len: 1,
        };
        assert!(unsafe { build(&nodes, &[]) }.is_err());
        nodes[1].text = empty_span();
        let view = unsafe { build(&nodes, &[]) }.unwrap();
        assert_eq!(
            view.data().get("values").unwrap().unwrap().len().unwrap(),
            0
        );
    }
}
