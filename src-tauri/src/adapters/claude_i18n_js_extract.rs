use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

pub(crate) struct AnchoredTargetKeys {
    pub keys: HashSet<String>,
    pub min_len: usize,
    pub max_len: usize,
}

#[derive(Default)]
pub(crate) struct AnchoredExtractOut {
    pub prio1_obj: HashMap<String, String>,
    pub prio2_pos: HashMap<String, String>,
    pub prio3_var: HashMap<String, String>,
}

impl AnchoredTargetKeys {
    pub fn from_set(keys: HashSet<String>) -> Option<Self> {
        (!keys.is_empty()).then(|| {
            let min_len = keys.iter().map(String::len).min().unwrap_or(1);
            let max_len = keys.iter().map(String::len).max().unwrap_or(80);
            Self { keys, min_len, max_len }
        })
    }
}

fn is_byte_escaped(bytes: &[u8], idx: usize) -> bool {
    let (mut bs, mut j) = (0usize, idx);
    while j > 0 && bytes[j - 1] == b'\\' {
        bs += 1;
        j -= 1;
    }
    (bs & 1) == 1
}

fn has_unescaped_template_expr(inner: &str) -> bool {
    let bytes = inner.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if bytes[i] == b'$' && bytes.get(i + 1) == Some(&b'{') {
            return true;
        }
        i += 1;
    }
    false
}

pub(crate) fn decode_js_string_literal(raw_lit: &str) -> Option<String> {
    let bytes = raw_lit.as_bytes();
    if bytes.len() < 2 {
        return None;
    }
    let q = bytes[0];
    if !matches!(q, b'"' | b'\'' | b'`') || bytes[bytes.len() - 1] != q {
        return None;
    }
    let inner = &raw_lit[1..raw_lit.len() - 1];
    if q == b'`' && has_unescaped_template_expr(inner) {
        return None;
    }
    if q == b'"' && !inner.contains("\\'") && !inner.contains("\\x") {
        if let Ok(decoded) = serde_json::from_str::<String>(raw_lit) {
            return Some(decoded);
        }
    }

    let mut json_buf = String::with_capacity(inner.len() + 4);
    json_buf.push('"');
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            let next = chars.next()?;
            match next {
                '\'' | '`' => json_buf.push(next),
                'x' => {
                    let h1 = chars.next()?;
                    let h2 = chars.next()?;
                    if !h1.is_ascii_hexdigit() || !h2.is_ascii_hexdigit() {
                        return None;
                    }
                    let _ = write!(json_buf, "\\u00{h1}{h2}");
                }
                'v' => json_buf.push_str("\\u000b"),
                '0' => json_buf.push_str("\\u0000"),
                '"' | '\\' | '/' | 'b' | 'f' | 'n' | 'r' | 't' | 'u' => {
                    json_buf.push('\\');
                    json_buf.push(next);
                }
                other => json_buf.push(other),
            }
        } else if c == '"' {
            json_buf.push_str("\\\"");
        } else if c == '\n' {
            json_buf.push_str("\\n");
        } else if c == '\r' {
            json_buf.push_str("\\r");
        } else if (c as u32) < 0x20 {
            let _ = write!(json_buf, "\\u{:04x}", c as u32);
        } else {
            json_buf.push(c);
        }
    }
    json_buf.push('"');
    serde_json::from_str::<String>(&json_buf).ok()
}

pub(crate) fn parse_js_quoted_string(slice: &str) -> Option<(String, usize)> {
    parse_str_forward(slice, 0)
}

fn parse_str_forward(src: &str, open_idx: usize) -> Option<(String, usize)> {
    let bytes = src.as_bytes();
    let q = *bytes.get(open_idx)?;
    if !matches!(q, b'"' | b'\'' | b'`') {
        return None;
    }
    let limit = (open_idx + 8192).min(bytes.len());
    let mut i = open_idx + 1;
    while i < limit {
        let b = bytes[i];
        if b == b'\\' {
            i += 2;
            continue;
        }
        if q != b'`' && (b == b'\n' || b == b'\r') {
            return None;
        }
        if b == q {
            let decoded = decode_js_string_literal(&src[open_idx..=i])?;
            return Some((decoded, i + 1));
        }
        i += 1;
    }
    None
}

fn parse_str_backward(src: &str, close_idx: usize) -> Option<(String, usize)> {
    let bytes = src.as_bytes();
    let q = *bytes.get(close_idx)?;
    if !matches!(q, b'"' | b'\'' | b'`') {
        return None;
    }
    let limit = close_idx.saturating_sub(8192);
    let mut i = close_idx;
    while i > limit {
        i -= 1;
        let b = bytes[i];
        if b == q && !is_byte_escaped(bytes, i) {
            let decoded = decode_js_string_literal(&src[i..=close_idx])?;
            return Some((decoded, i));
        }
        if q != b'`' && (b == b'\n' || b == b'\r') {
            return None;
        }
    }
    None
}

fn same_object_level(seg: &str) -> bool {
    let (bytes, mut depth, mut i, mut quote) = (seg.as_bytes(), 0usize, 0usize, None::<u8>);
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
        } else if matches!(b, b'"' | b'\'' | b'`') {
            quote = Some(b);
        } else if b == b'{' {
            depth += 1;
        } else if b == b'}' {
            if depth == 0 {
                return false;
            }
            depth -= 1;
        }
        i += 1;
    }
    depth == 0
}

fn enclosing_open_delim_is_bracket(src: &str, pos: usize) -> bool {
    let bytes = src.as_bytes();
    let limit = pos.saturating_sub(512);
    let mut i = pos;
    let (mut paren, mut bracket, mut brace) = (0usize, 0usize, 0usize);
    while i > limit {
        i -= 1;
        let b = bytes[i];
        if matches!(b, b'"' | b'\'') && !is_byte_escaped(bytes, i) {
            let q = b;
            while i > limit {
                i -= 1;
                if bytes[i] == q && !is_byte_escaped(bytes, i) {
                    break;
                }
                if bytes[i] == b'\n' || bytes[i] == b'\r' {
                    return false;
                }
            }
            continue;
        }
        match b {
            b')' => paren += 1,
            b']' => bracket += 1,
            b'}' => brace += 1,
            b'(' if paren == 0 => return false,
            b'(' => paren -= 1,
            b'{' if brace == 0 => return false,
            b'{' => brace -= 1,
            b'[' if bracket == 0 => return true,
            b'[' => bracket -= 1,
            _ => {}
        }
    }
    false
}

fn is_js_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b == b'$'
}

fn is_js_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

fn strip_trailing_ident_eq(before: &str) -> Option<&str> {
    let t = before.trim_end_matches(|c: char| c.is_ascii_whitespace());
    let before_eq = t.strip_suffix('=')?;
    if before_eq
        .as_bytes()
        .last()
        .is_some_and(|b| matches!(b, b'=' | b'!' | b'<' | b'>'))
    {
        return None;
    }
    let t2 = before_eq.trim_end_matches(|c: char| c.is_ascii_whitespace());
    let bytes = t2.as_bytes();
    if bytes.is_empty() || !is_js_ident_continue(*bytes.last()?) {
        return None;
    }
    let mut start = bytes.len() - 1;
    while start > 0 && is_js_ident_continue(bytes[start - 1]) {
        start -= 1;
    }
    if !is_js_ident_start(bytes[start]) {
        return None;
    }
    Some(t2[..start].trim_end_matches(|c: char| c.is_ascii_whitespace()))
}

fn find_trailing_comma_ident_eq(before: &str) -> Option<usize> {
    let prefix = strip_trailing_ident_eq(before)?;
    prefix.ends_with(',').then(|| prefix.len() - 1)
}

fn ends_with_decl_or_comma_ident_eq(before: &str) -> bool {
    let Some(prefix) = strip_trailing_ident_eq(before) else {
        return false;
    };
    if prefix.ends_with(',') || prefix.ends_with(';') {
        return true;
    }
    for kw in ["let", "var", "const"] {
        if let Some(rest) = prefix.strip_suffix(kw) {
            if rest.is_empty()
                || !rest
                    .as_bytes()
                    .last()
                    .is_some_and(|b| is_js_ident_continue(*b))
            {
                return true;
            }
        }
    }
    false
}

fn ends_with_id_prop_colon(before: &str) -> bool {
    let Some(before_colon) = before.trim_end_matches(|c: char| c.is_ascii_whitespace()).strip_suffix(':') else {
        return false;
    };
    let t2 = before_colon.trim_end_matches(|c: char| c.is_ascii_whitespace());
    let Some(rest) = t2.strip_suffix("id").or_else(|| t2.strip_suffix("\"id\"")).or_else(|| t2.strip_suffix("'id'")) else {
        return false;
    };
    rest.is_empty() || rest.as_bytes().last().is_some_and(|b| b.is_ascii_whitespace() || matches!(b, b'{' | b','))
}

fn is_valid_format_message_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 80 && !id.chars().any(|c| c.is_whitespace() || matches!(c, '{' | '}' | '"' | '\''))
}

fn skip_ws(s: &str) -> &str {
    s.trim_start_matches(|c: char| c.is_ascii_whitespace())
}

fn try_parse_named_prop<'a>(s: &'a str, prop: &str) -> Option<(String, &'a str)> {
    let rest = skip_ws(s);
    let after_name = rest
        .strip_prefix(prop)
        .or_else(|| rest.strip_prefix('"')?.strip_prefix(prop)?.strip_prefix('"'))
        .or_else(|| rest.strip_prefix('\'')?.strip_prefix(prop)?.strip_prefix('\''))?;
    let val_slice = skip_ws(skip_ws(after_name).strip_prefix(':')?);
    let (val, consumed) = parse_js_quoted_string(val_slice)?;
    Some((val, &val_slice[consumed..]))
}

fn rfind_prev_non_ws(bytes: &[u8], mut idx: usize) -> usize {
    while idx > 0 && bytes[idx - 1].is_ascii_whitespace() {
        idx -= 1;
    }
    idx
}

pub(crate) fn extract_js_format_messages(src: &str, out: &mut HashMap<String, String>) {
    let needle = "defaultMessage";
    let mut search_from = 0usize;
    while let Some(rel) = src[search_from..].find(needle) {
        let key_pos = search_from + rel;
        search_from = key_pos + needle.len();
        if key_pos > 0 && is_js_ident_continue(src.as_bytes()[key_pos - 1]) {
            continue;
        }
        let after_key = &src[key_pos + needle.len()..];
        let after_key_trim = after_key
            .strip_prefix('"')
            .or_else(|| after_key.strip_prefix('\''))
            .unwrap_or(after_key);
        let Some(after_colon) = skip_ws(after_key_trim).strip_prefix(':') else {
            continue;
        };
        let dm_slice = skip_ws(after_colon);
        let Some((dm_val, dm_len)) = parse_js_quoted_string(dm_slice) else {
            continue;
        };
        let after_dm = &dm_slice[dm_len..];

        let mut found_id: Option<String> = None;
        if let Some(after_comma) = skip_ws(after_dm).strip_prefix(',') {
            if let Some((id_val, _)) = try_parse_named_prop(after_comma, "id") {
                found_id = Some(id_val);
            } else if let Some((_, after_desc)) = try_parse_named_prop(after_comma, "description") {
                if let Some(after_desc_comma) = skip_ws(after_desc).strip_prefix(',') {
                    if let Some((id_val, _)) = try_parse_named_prop(after_desc_comma, "id") {
                        found_id = Some(id_val);
                    }
                }
            }
        }

        if found_id.is_none() {
            let mut safe_start = key_pos.saturating_sub(320);
            while safe_start < key_pos && !src.is_char_boundary(safe_start) {
                safe_start += 1;
            }
            let prefix = &src[safe_start..key_pos];
            let obj_prefix = match prefix.rfind('{') {
                Some(b) => &prefix[b + 1..],
                None => prefix,
            };
            if !obj_prefix.contains('}') {
                if let Some((id_val, rest)) = try_parse_named_prop(obj_prefix, "id") {
                    if let Some(after_comma) = skip_ws(rest).strip_prefix(',') {
                        let tail = skip_ws(after_comma);
                        if tail.is_empty() || tail == "\"" || tail == "'" {
                            found_id = Some(id_val);
                        } else if let Some((_, after_desc)) =
                            try_parse_named_prop(after_comma, "description")
                        {
                            if let Some(after_desc_comma) = skip_ws(after_desc).strip_prefix(',') {
                                let tail2 = skip_ws(after_desc_comma);
                                if tail2.is_empty() || tail2 == "\"" || tail2 == "'" {
                                    found_id = Some(id_val);
                                }
                            }
                        }
                    }
                }
            }
        }

        if let Some(id) = found_id {
            if is_valid_format_message_id(&id) {
                out.entry(id).or_insert(dm_val);
            }
        }
    }
}

fn parse_colon_str_after_prop(src: &str, abs_prop_end: usize, max_colon_pos: usize) -> Option<(String, usize)> {
    let bytes = src.as_bytes();
    let mut cur = abs_prop_end;
    if cur < max_colon_pos && matches!(bytes[cur], b'"' | b'\'') {
        cur += 1;
    }
    while cur < max_colon_pos && bytes[cur].is_ascii_whitespace() {
        cur += 1;
    }
    if cur >= max_colon_pos || bytes[cur] != b':' {
        return None;
    }
    cur += 1;
    while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
        cur += 1;
    }
    parse_str_forward(src, cur)
}

fn find_dm_in_enclosing_object(src: &str, ks: usize, ke: usize) -> Option<String> {
    let mut lb = ks.saturating_sub(8192);
    while lb < ks && !src.is_char_boundary(lb) {
        lb += 1;
    }
    let seg_back = &src[lb..ks];
    let mut search_end = seg_back.len();
    while let Some(dm_rel) = seg_back[..search_end].rfind("defaultMessage") {
        search_end = dm_rel;
        let abs_dm = lb + dm_rel;
        if abs_dm > 0 && is_js_ident_continue(src.as_bytes()[abs_dm - 1]) {
            continue;
        }
        if let Some((dm_val, dm_end)) =
            parse_colon_str_after_prop(src, abs_dm + "defaultMessage".len(), ks)
        {
            if dm_end <= ks && same_object_level(&src[dm_end..ks]) {
                return Some(dm_val);
            }
        }
        break;
    }

    let mut rf = (ke + 2048).min(src.len());
    while rf > ke && !src.is_char_boundary(rf) {
        rf -= 1;
    }
    let seg_fwd = &src[ke..rf];
    let mut fwd_from = 0usize;
    while let Some(dm_rel) = seg_fwd[fwd_from..].find("defaultMessage") {
        let pos_in_seg = fwd_from + dm_rel;
        fwd_from = pos_in_seg + "defaultMessage".len();
        let abs_dm = ke + pos_in_seg;
        if abs_dm > 0 && is_js_ident_continue(src.as_bytes()[abs_dm - 1]) {
            continue;
        }
        if !same_object_level(&seg_fwd[..pos_in_seg]) {
            break;
        }
        if let Some((dm_val, _)) =
            parse_colon_str_after_prop(src, abs_dm + "defaultMessage".len(), rf)
        {
            return Some(dm_val);
        }
        break;
    }
    None
}

pub(crate) fn extract_anchored_js_messages_into(
    src: &str,
    targets: &AnchoredTargetKeys,
    out: &mut AnchoredExtractOut,
) {
    let bytes = src.as_bytes();
    let n = bytes.len();
    let max_scan = targets.max_len + 16;
    let mut ks = 0usize;

    while ks + targets.min_len + 2 <= n {
        let q = bytes[ks];
        if (q != b'"' && q != b'\'') || is_byte_escaped(bytes, ks) {
            ks += 1;
            continue;
        }
        let scan_limit = (ks + 1 + max_scan).min(n);
        let mut i = ks + 1;
        let mut has_backslash = false;
        let mut close_idx: Option<usize> = None;
        while i < scan_limit {
            let b = bytes[i];
            if b == b'\\' {
                has_backslash = true;
                i += 2;
                continue;
            }
            if b == b'\n' || b == b'\r' {
                break;
            }
            if b == q {
                close_idx = Some(i);
                break;
            }
            i += 1;
        }
        let Some(c_idx) = close_idx else {
            ks += 1;
            continue;
        };
        let raw_inner_len = c_idx - (ks + 1);
        if raw_inner_len < targets.min_len {
            ks += 1;
            continue;
        }
        let matched_key = if !has_backslash {
            (raw_inner_len <= targets.max_len)
                .then(|| &src[ks + 1..c_idx])
                .filter(|cand| targets.keys.contains(*cand))
                .map(str::to_string)
        } else {
            decode_js_string_literal(&src[ks..=c_idx]).filter(|k| targets.keys.contains(k.as_str()))
        };
        let Some(key) = matched_key else {
            ks += 1;
            continue;
        };

        let ke = c_idx + 1;
        let mut a = ke;
        while a < n && bytes[a].is_ascii_whitespace() {
            a += 1;
        }
        let after_ch = bytes.get(a).copied();
        if after_ch == Some(b':') {
            ks += 1;
            continue;
        }

        let mut win_start = ks.saturating_sub(48);
        while win_start < ks && !src.is_char_boundary(win_start) {
            win_start += 1;
        }
        let before_win = &src[win_start..ks];

        if matches!(after_ch, Some(b',') | Some(b'}')) && ends_with_id_prop_colon(before_win) {
            if let Some(dm) = find_dm_in_enclosing_object(src, ks, ke) {
                out.prio1_obj.entry(key).or_insert(dm);
                ks = ke;
                continue;
            }
        }

        let b_opt = rfind_prev_non_ws(bytes, ks);

        if matches!(after_ch, Some(b',') | Some(b')')) && b_opt > 0 && bytes[b_opt - 1] == b',' {
            let b2 = rfind_prev_non_ws(bytes, b_opt - 1);
            if b2 > 0 && matches!(bytes[b2 - 1], b'"' | b'\'' | b'`') {
                if let Some((prev_val, prev_start)) = parse_str_backward(src, b2 - 1) {
                    let b3 = rfind_prev_non_ws(bytes, prev_start);
                    if !targets.keys.contains(prev_val.as_str())
                        && b3 > 0
                        && matches!(bytes[b3 - 1], b',' | b'(')
                        && !enclosing_open_delim_is_bracket(src, prev_start)
                    {
                        out.prio2_pos.entry(key).or_insert(prev_val);
                        ks = ke;
                        continue;
                    }
                }
            }
        }

        if matches!(after_ch, Some(b',') | Some(b';') | Some(b'}')) {
            if let Some(comma_rel) = find_trailing_comma_ident_eq(before_win) {
                let b2 = rfind_prev_non_ws(bytes, win_start + comma_rel);
                if b2 > 0 && matches!(bytes[b2 - 1], b'"' | b'\'' | b'`') {
                    if let Some((prev_val, prev_start)) = parse_str_backward(src, b2 - 1) {
                        if !targets.keys.contains(prev_val.as_str()) {
                            let mut pb_start = prev_start.saturating_sub(48);
                            while pb_start < prev_start && !src.is_char_boundary(pb_start) {
                                pb_start += 1;
                            }
                            if ends_with_decl_or_comma_ident_eq(&src[pb_start..prev_start]) {
                                out.prio3_var.entry(key).or_insert(prev_val);
                                ks = ke;
                                continue;
                            }
                        }
                    }
                }
            }
        }
        ks += 1;
    }
}
