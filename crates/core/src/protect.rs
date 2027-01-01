use crate::types::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtectedKind {
    Url,
    Email,
    Domain,
    IpOrCidr,
    MacAddress,
    FilePath,
    Version,
    Guid,
    HashOrKey,
    CommandOrFlag,
    SqlOrStructured,
    CodeBlock,
    Identifier,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProtectedSpan {
    pub range: Range,
    pub kind: ProtectedKind,
}

pub(crate) const COMMON_FILE_EXTS: &[&str] = &[
    "txt", "md", "yaml", "yml", "json", "toml", "ini", "cfg", "conf", "log", "csv", "tsv", "xml",
    "html", "htm", "css", "js", "ts", "rs", "py", "go", "java", "c", "h", "cpp", "sh", "bat",
    "cmd", "ps1", "psm1", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "pdf", "png", "jpg", "jpeg",
    "gif", "svg", "zip", "tar", "gz", "exe", "dll", "so", "dylib", "lock", "sql", "env",
];

struct Candidate {
    start: usize,
    end: usize,
    kind: ProtectedKind,
}

impl Candidate {
    fn len(&self) -> usize {
        self.end - self.start
    }
}

/// Return protected technical spans sorted by `start` with non-overlapping ranges.
pub fn detect_protected(text: &str) -> Vec<ProtectedSpan> {
    let bytes = text.as_bytes();
    let mut cands: Vec<Candidate> = Vec::new();

    // 1. Fenced code blocks and inline code.
    let code_spans = scan_code_blocks(text, bytes);
    for &(s, e) in &code_spans {
        cands.push(Candidate {
            start: s,
            end: e,
            kind: ProtectedKind::CodeBlock,
        });
    }

    // 2. Structural multi-token constructs (JSON arrays/objects, tags, SQL, YAML).
    scan_json(text, bytes, &code_spans, &mut cands);
    scan_tags(text, bytes, &code_spans, &mut cands);
    scan_assignments(text, &mut cands);
    scan_sql_lines(text, bytes, &code_spans, &mut cands);
    scan_yaml_lines(text, bytes, &code_spans, &mut cands);

    // 3. Token-level classification.
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let end = i;
        if overlaps_any(start, end, &code_spans) {
            continue;
        }
        if let Some((ts, te, kind)) = classify_token(text, start, end) {
            cands.push(Candidate {
                start: ts,
                end: te,
                kind,
            });
        }
    }

    // Deterministic non-overlapping selection: earliest start, then longest, then kind rank.
    cands.sort_by(|a, b| {
        a.start
            .cmp(&b.start)
            .then_with(|| b.len().cmp(&a.len()))
            .then_with(|| kind_rank(a.kind).cmp(&kind_rank(b.kind)))
    });

    let mut out: Vec<ProtectedSpan> = Vec::new();
    let mut last_end = 0usize;
    for c in cands {
        if c.start < last_end {
            continue;
        }
        if let Some(range) = Range::new(text, c.start, c.end) {
            out.push(ProtectedSpan {
                range,
                kind: c.kind,
            });
            last_end = c.end;
        }
    }
    out
}

fn kind_rank(k: ProtectedKind) -> u8 {
    match k {
        ProtectedKind::CodeBlock => 0,
        ProtectedKind::Url => 1,
        ProtectedKind::Email => 2,
        ProtectedKind::IpOrCidr => 3,
        ProtectedKind::MacAddress => 4,
        ProtectedKind::Guid => 5,
        ProtectedKind::HashOrKey => 6,
        ProtectedKind::FilePath => 7,
        ProtectedKind::Version => 8,
        ProtectedKind::Domain => 9,
        ProtectedKind::SqlOrStructured => 10,
        ProtectedKind::CommandOrFlag => 11,
        ProtectedKind::Identifier => 12,
    }
}

fn overlaps_any(start: usize, end: usize, spans: &[(usize, usize)]) -> bool {
    spans.iter().any(|&(s, e)| start < e && s < end)
}

fn scan_code_blocks(text: &str, bytes: &[u8]) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    // Fenced blocks: ``` ... ```
    let mut i = 0usize;
    while i + 3 <= bytes.len() {
        if &bytes[i..i + 3] == b"```" {
            let mut j = i + 3;
            let mut closed = None;
            while j + 3 <= bytes.len() {
                if &bytes[j..j + 3] == b"```" {
                    closed = Some(j + 3);
                    break;
                }
                j += 1;
            }
            let end = closed.unwrap_or(bytes.len());
            spans.push((i, end));
            i = end;
        } else {
            i += 1;
        }
    }
    // Inline code: `...` on a single line, outside fenced blocks.
    let mut k = 0usize;
    while k < bytes.len() {
        if bytes[k] == b'`' && !overlaps_any(k, k + 1, &spans) {
            let mut j = k + 1;
            let mut found = None;
            while j < bytes.len() && bytes[j] != b'\n' {
                if bytes[j] == b'`' {
                    found = Some(j + 1);
                    break;
                }
                j += 1;
            }
            if let Some(end) = found
                && end > k + 1
            {
                spans.push((k, end));
                k = end;
                continue;
            }
        }
        k += 1;
    }
    let _ = text;
    spans.sort_by_key(|&(s, _)| s);
    spans
}

fn scan_json(text: &str, bytes: &[u8], code: &[(usize, usize)], out: &mut Vec<Candidate>) {
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if (b == b'{' || b == b'[') && !overlaps_any(i, i + 1, code) {
            let open = b;
            let close = if b == b'{' { b'}' } else { b']' };
            let mut stack: Vec<u8> = vec![close];
            let mut j = i + 1;
            let mut in_str = false;
            let mut escaped = false;
            let mut end = None;
            while j < bytes.len() && j - i < 4096 {
                let c = bytes[j];
                if in_str {
                    if escaped {
                        escaped = false;
                    } else if c == b'\\' {
                        escaped = true;
                    } else if c == b'"' {
                        in_str = false;
                    }
                } else if c == b'"' {
                    in_str = true;
                } else if c == b'{' {
                    stack.push(b'}');
                } else if c == b'[' {
                    stack.push(b']');
                } else if c == b'}' || c == b']' {
                    if stack.last() == Some(&c) {
                        stack.pop();
                        if stack.is_empty() {
                            end = Some(j + 1);
                            break;
                        }
                    } else {
                        break;
                    }
                } else if c == b'\n' && stack.len() == 1 {
                    // Single-line JSON only unless nested; allow newlines inside.
                }
                j += 1;
            }
            let _ = open;
            if let Some(e) = end {
                let slice = &text[i..e];
                if slice.contains('"') && (slice.contains(':') || slice.contains(',')) {
                    out.push(Candidate {
                        start: i,
                        end: e,
                        kind: ProtectedKind::SqlOrStructured,
                    });
                    i = e;
                    continue;
                }
            }
        }
        i += 1;
    }
}

fn scan_tags(text: &str, bytes: &[u8], code: &[(usize, usize)], out: &mut Vec<Candidate>) {
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'<' && !overlaps_any(i, i + 1, code) && i + 2 < bytes.len() {
            let mut j = i + 1;
            if bytes[j] == b'/' {
                j += 1;
            }
            if j < bytes.len() && bytes[j].is_ascii_alphabetic() {
                let name_start = j;
                while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'-') {
                    j += 1;
                }
                if j > name_start {
                    let mut k = j;
                    let mut ok = false;
                    let limit = (i + 512).min(bytes.len());
                    while k < limit {
                        let c = bytes[k];
                        if c == b'\n' || c == b'\r' {
                            break;
                        }
                        if c == b'>' {
                            ok = true;
                            break;
                        }
                        k += 1;
                    }
                    if ok {
                        let end = k + 1;
                        let slice = &text[i..end];
                        let allowed = slice.bytes().all(|b| {
                            b.is_ascii_alphanumeric()
                                || matches!(
                                    b,
                                    b'<' | b'>'
                                        | b'/'
                                        | b'-'
                                        | b'='
                                        | b'"'
                                        | b'\''
                                        | b':'
                                        | b'.'
                                        | b'_'
                                        | b' '
                                        | b'!'
                                        | b'?'
                                        | b'#'
                                )
                        });
                        if allowed {
                            out.push(Candidate {
                                start: i,
                                end,
                                kind: ProtectedKind::SqlOrStructured,
                            });
                            i = end;
                            continue;
                        }
                    }
                }
            }
        }
        i += 1;
    }
}

fn scan_assignments(text: &str, out: &mut Vec<Candidate>) {
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        let Some((lhs, rhs)) = line.split_once('=') else {
            continue;
        };
        let name = lhs.trim();
        if !name.is_empty()
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            && rhs.contains(['+', '-', '*', '/', '%', '^'])
            && rhs.bytes().any(|b| b.is_ascii_alphanumeric())
        {
            out.push(Candidate {
                start,
                end: start + line.trim_end().len(),
                kind: ProtectedKind::SqlOrStructured,
            });
        }
    }
}

fn scan_sql_lines(text: &str, bytes: &[u8], code: &[(usize, usize)], out: &mut Vec<Candidate>) {
    const KEYWORDS: &[&str] = &["SELECT", "INSERT", "UPDATE", "DELETE", "WHERE"];
    let mut line_start = 0usize;
    let mut pos = 0usize;
    let len = bytes.len();
    while pos <= len {
        if pos == len || bytes[pos] == b'\n' {
            let line_end = pos;
            if !overlaps_any(line_start, line_end, code) {
                let line = &text[line_start..line_end];
                let mut off = 0usize;
                let mut found = None;
                for tok in line.split_whitespace() {
                    if let Some(p) = line[off..].find(tok) {
                        let abs = line_start + off + p;
                        off = off + p + tok.len();
                        let clean = tok.trim_matches(|c: char| !c.is_ascii_alphanumeric());
                        if KEYWORDS.contains(&clean) {
                            found = Some(abs + (tok.len() - tok.trim_start().len()));
                            break;
                        }
                        let _ = abs;
                    }
                }
                if let Some(start) = found {
                    let trimmed_end = line_start + line.trim_end().len();
                    if trimmed_end > start {
                        out.push(Candidate {
                            start,
                            end: trimmed_end,
                            kind: ProtectedKind::SqlOrStructured,
                        });
                    }
                }
            }
            line_start = pos + 1;
        }
        pos += 1;
    }
}

fn scan_yaml_lines(text: &str, bytes: &[u8], code: &[(usize, usize)], out: &mut Vec<Candidate>) {
    let mut line_start = 0usize;
    let mut pos = 0usize;
    let len = bytes.len();
    while pos <= len {
        if pos == len || bytes[pos] == b'\n' {
            let line_end = pos;
            if !overlaps_any(line_start, line_end, code) {
                let raw = &text[line_start..line_end];
                let trimmed = raw.trim();
                let lead = raw.len() - raw.trim_start().len();
                if !trimmed.is_empty()
                    && !trimmed.starts_with('#')
                    && trimmed.is_ascii()
                    && let Some(colon) = trimmed.find(':')
                {
                    let after = &trimmed[colon + 1..];
                    if after.is_empty() || after.starts_with(' ') || after.starts_with('\t') {
                        let key = trimmed[..colon].trim();
                        let value = after.trim();
                        // YAML keys and values must look like real words: they need at least
                        // one vowel (or a digit) so wrong-layout consonant-only strings like
                        // "ghbdtn: vbh" are not mistaken for YAML.
                        let key_has_vowel = key.bytes().any(|b| {
                            matches!(
                                b.to_ascii_lowercase(),
                                b'a' | b'e' | b'i' | b'o' | b'u' | b'y'
                            )
                        });
                        let value_has_vowel_or_digit = value.bytes().any(|b| {
                            matches!(
                                b.to_ascii_lowercase(),
                                b'a' | b'e' | b'i' | b'o' | b'u' | b'y'
                            ) || b.is_ascii_digit()
                        });
                        let key_ok = !key.is_empty()
                            && !key.contains(' ')
                            && key_has_vowel
                            && key.bytes().all(|b| {
                                b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-')
                            });
                        let value_ok = !value.is_empty()
                            && value_has_vowel_or_digit
                            && value.bytes().any(|b| b.is_ascii_alphanumeric())
                            && (!value.contains(' ')
                                || value.bytes().any(|b| {
                                    matches!(
                                        b,
                                        b'_' | b'.'
                                            | b':'
                                            | b'='
                                            | b'/'
                                            | b'{'
                                            | b'['
                                            | b'"'
                                            | b'\''
                                            | b'#'
                                            | b'-'
                                    ) || b.is_ascii_digit()
                                }));
                        if key_ok && value_ok {
                            out.push(Candidate {
                                start: line_start + lead,
                                end: line_start + lead + trimmed.len(),
                                kind: ProtectedKind::SqlOrStructured,
                            });
                        }
                    }
                }
            }
            line_start = pos + 1;
        }
        pos += 1;
    }
}

fn is_ascii_path_char(b: u8) -> bool {
    b.is_ascii_alphanumeric()
        || matches!(
            b,
            b'.' | b'_' | b'-' | b'/' | b'\\' | b'~' | b':' | b'@' | b'%' | b'+'
        )
}

fn classify_token(text: &str, start: usize, end: usize) -> Option<(usize, usize, ProtectedKind)> {
    let raw = &text[start..end];
    let lead_chars = raw
        .char_indices()
        .take_while(|(_, c)| matches!(c, '"' | '\'' | '(' | '[' | '{' | '<' | '«' | '“'))
        .count();
    let mut ts = start;
    let mut te = end;
    if lead_chars > 0 {
        let mut consumed = 0usize;
        for (idx, c) in raw.char_indices() {
            if matches!(c, '"' | '\'' | '(' | '[' | '{' | '<' | '«' | '“') {
                consumed = idx + c.len_utf8();
            } else {
                break;
            }
        }
        let _ = lead_chars;
        ts = start + consumed;
    }
    while te > ts {
        let Some(c) = text[ts..te].chars().next_back() else {
            break;
        };
        if matches!(
            c,
            '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '>' | '"' | '\'' | '»' | '”'
        ) {
            // Keep trailing '.' '/' etc only if it is part of a path like a.b; generic strip.
            te -= c.len_utf8();
        } else {
            break;
        }
    }
    if te <= ts {
        return None;
    }
    let s = &text[ts..te];
    let kind = classify_core(s)?;
    Some((ts, te, kind))
}

fn classify_core(s: &str) -> Option<ProtectedKind> {
    let lower = s.to_ascii_lowercase();
    // URL
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("ftp://")
        || lower.starts_with("www.")
    {
        return Some(ProtectedKind::Url);
    }
    // Email
    if let Some((local, domain)) = s.split_once('@')
        && !local.is_empty()
        && local
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'%' | b'+' | b'-'))
        && domain.contains('.')
        && valid_domain(domain)
    {
        return Some(ProtectedKind::Email);
    }
    // MAC address
    if is_mac(s) {
        return Some(ProtectedKind::MacAddress);
    }
    // IPv4 / CIDR / IPv6
    if is_ip_or_cidr(s) {
        return Some(ProtectedKind::IpOrCidr);
    }
    // GUID
    if is_guid(s) {
        return Some(ProtectedKind::Guid);
    }
    // Hash or long opaque token
    if is_hash_or_token(s) {
        return Some(ProtectedKind::HashOrKey);
    }
    // Version
    if is_version(s) {
        return Some(ProtectedKind::Version);
    }
    // Windows or POSIX paths
    if is_path(s) {
        return Some(ProtectedKind::FilePath);
    }
    // File name with extension. Unknown extensions need a strong ASCII-only hint
    // (uppercase/digit/underscore/long extension) so wrong-layout words containing
    // mapped punctuation are not accidentally protected.
    if let Some(ext) = filename_ext(s) {
        let ext_lower = ext.to_ascii_lowercase();
        if COMMON_FILE_EXTS.contains(&ext_lower.as_str()) {
            return Some(ProtectedKind::FilePath);
        }
        if ext.len() >= 2 && ext.len() <= 8 && {
            let base = s.rsplit_once('.').map(|(b, _)| b).unwrap_or("");
            base.bytes()
                .any(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
                || ext.len() >= 5
        } {
            return Some(ProtectedKind::FilePath);
        }
    }
    // Domain
    if valid_domain(s) {
        return Some(ProtectedKind::Domain);
    }
    // CLI flags
    if is_flag(s) {
        return Some(ProtectedKind::CommandOrFlag);
    }
    // PowerShell Verb-Noun cmdlet
    if is_cmdlet(s) {
        return Some(ProtectedKind::CommandOrFlag);
    }
    // Identifiers
    if is_identifier(s) {
        return Some(ProtectedKind::Identifier);
    }
    None
}

const KNOWN_TLDS: &[&str] = &[
    "com", "org", "net", "ru", "su", "io", "dev", "app", "ai", "biz", "info", "edu", "gov", "mil",
    "int", "me", "co", "uk", "de", "fr", "es", "it", "nl", "pl", "cz", "tr", "cn", "jp", "in",
    "br", "ca", "au", "us", "ch", "se", "no", "fi", "dk", "be", "at", "pt", "gr", "il", "kr", "tw",
    "hk", "sg", "nz", "za", "mx", "ar", "cl", "ua", "kz", "by", "local", "internal", "test",
    "example", "xyz", "online", "site", "tech", "cloud", "shop", "blog", "page", "pro",
];

fn valid_domain(s: &str) -> bool {
    if !s.is_ascii() || s.contains('/') || s.contains('\\') || s.contains(':') || s.contains('@') {
        return false;
    }
    let labels: Vec<&str> = s.split('.').collect();
    if labels.len() < 2 {
        return false;
    }
    let Some(tld) = labels.last() else {
        return false;
    };
    if tld.len() < 2 || tld.len() > 24 || !tld.bytes().all(|b| b.is_ascii_alphabetic()) {
        return false;
    }
    if !KNOWN_TLDS.contains(&tld.to_ascii_lowercase().as_str()) {
        return false;
    }
    let mut has_dot_label = false;
    for label in &labels {
        if label.is_empty() || label.len() > 63 {
            return false;
        }
        if !label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return false;
        }
        if label.starts_with('-') || label.ends_with('-') {
            return false;
        }
        let _ = &mut has_dot_label;
    }
    true
}

fn is_mac(s: &str) -> bool {
    let sep = if s.contains(':') {
        ':'
    } else if s.contains('-') {
        '-'
    } else {
        return false;
    };
    let parts: Vec<&str> = s.split(sep).collect();
    let ok_hex = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_hexdigit());
    if parts.len() == 6 && parts.iter().all(|p| p.len() == 2 && ok_hex(p)) {
        return true;
    }
    if parts.len() == 3 && parts.iter().all(|p| p.len() == 4 && ok_hex(p)) {
        return true;
    }
    false
}

fn is_ip_or_cidr(s: &str) -> bool {
    let (addr, prefix) = match s.split_once('/') {
        Some((a, p)) => (a, Some(p)),
        None => (s, None),
    };
    if let Some(p) = prefix {
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) || p.len() > 2 {
            return false;
        }
    } else if s.contains('/') {
        return false;
    }
    // IPv4?
    let v4_parts: Vec<&str> = addr.split('.').collect();
    if v4_parts.len() == 4 {
        let all_ok = v4_parts.iter().all(|p| {
            !p.is_empty()
                && p.len() <= 3
                && p.bytes().all(|b| b.is_ascii_digit())
                && p.parse::<u16>().is_ok_and(|v| v <= 255)
        });
        if all_ok {
            return true;
        }
    }
    // IPv6 / simplified CIDR-less IPv6
    if addr.contains(':')
        && addr
            .bytes()
            .all(|b| b.is_ascii_hexdigit() || b == b':' || b == b'.')
    {
        let groups: Vec<&str> = addr.split(':').filter(|p| !p.is_empty()).collect();
        if addr.contains("::") && !groups.is_empty() {
            return groups
                .iter()
                .all(|g| g.len() <= 4 && g.bytes().all(|b| b.is_ascii_hexdigit()));
        }
        if groups.len() >= 3 {
            return groups
                .iter()
                .all(|g| g.len() <= 4 && g.bytes().all(|b| b.is_ascii_hexdigit()));
        }
    }
    false
}

fn is_guid(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 36 {
        return false;
    }
    for (i, &c) in b.iter().enumerate() {
        let ok = match i {
            8 | 13 | 18 | 23 => c == b'-',
            _ => c.is_ascii_hexdigit(),
        };
        if !ok {
            return false;
        }
    }
    true
}

fn is_hash_or_token(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("0x")
        && rest.len() >= 8
        && rest.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return true;
    }
    if s.len() >= 32 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return true;
    }
    if s.len() >= 24
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        let has_digit = s.bytes().any(|b| b.is_ascii_digit());
        let has_upper = s.bytes().any(|b| b.is_ascii_uppercase());
        let has_lower = s.bytes().any(|b| b.is_ascii_lowercase());
        if has_digit && (has_upper || has_lower) {
            return true;
        }
    }
    false
}

fn is_version(s: &str) -> bool {
    let body = s.strip_prefix(['v', 'V']).unwrap_or(s);
    if body.is_empty() || body.contains("..") {
        return false;
    }
    let parts: Vec<&str> = body.split('.').collect();
    if parts.len() < 2 {
        return false;
    }
    let all_ok = parts
        .iter()
        .all(|p| !p.is_empty() && p.len() <= 6 && p.bytes().all(|b| b.is_ascii_digit()));
    if !all_ok {
        return false;
    }
    let has_v = s.starts_with(['v', 'V']);
    if has_v {
        parts.len() >= 2
    } else {
        parts.len() >= 3
    }
}

fn is_path(s: &str) -> bool {
    if !s.is_ascii() || !s.bytes().all(is_ascii_path_char) {
        return false;
    }
    // Windows paths.
    if s.contains('\\') {
        let looks_drive = s.len() >= 4
            && s.as_bytes()[0].is_ascii_alphabetic()
            && s.as_bytes()[1] == b':'
            && s.as_bytes()[2] == b'\\';
        if looks_drive || s.starts_with("\\\\") || s.contains("\\") {
            return true;
        }
    }
    // POSIX paths with explicit prefix.
    if s.starts_with("./")
        || s.starts_with("../")
        || s.starts_with("~/")
        || (s.starts_with('/') && s.len() > 2 && s[1..].contains('/'))
    {
        return true;
    }
    // Multi-segment relative path like src/main.rs or crates/core.
    if s.contains('/') {
        let segs: Vec<&str> = s.split('/').collect();
        if segs.len() >= 2
            && segs.iter().all(|p| !p.is_empty())
            && (s.contains('.') || segs.len() >= 3)
        {
            return true;
        }
    }
    false
}

fn filename_ext(s: &str) -> Option<&str> {
    if !s.is_ascii() || s.len() < 3 {
        return None;
    }
    if !s
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    {
        return None;
    }
    if s.starts_with('.') || s.ends_with('.') {
        return None;
    }
    let (base, ext) = s.rsplit_once('.')?;
    if base.is_empty() || !base.bytes().any(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    if ext.is_empty() || ext.len() > 8 || !ext.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    Some(ext)
}

fn is_flag(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() < 2 || bytes[0] != b'-' {
        return false;
    }
    if bytes[1] == b'-' {
        bytes.len() >= 3 && bytes[2].is_ascii_alphabetic()
    } else {
        bytes[1].is_ascii_alphabetic()
    }
}

fn is_cmdlet(s: &str) -> bool {
    if !s.is_ascii() {
        return false;
    }
    let Some((verb, noun)) = s.split_once('-') else {
        return false;
    };
    if verb.is_empty() || noun.is_empty() || noun.contains('-') {
        return false;
    }
    let all_alnum = |p: &str| p.bytes().all(|b| b.is_ascii_alphanumeric());
    if !all_alnum(verb) || !all_alnum(noun) {
        return false;
    }
    let first_upper = |p: &str| p.bytes().next().is_some_and(|b| b.is_ascii_uppercase());
    first_upper(verb) && first_upper(noun) && verb.len() >= 2
}

fn is_identifier(s: &str) -> bool {
    if !s.is_ascii() || s.is_empty() {
        return false;
    }
    let has_alpha = s.bytes().any(|b| b.is_ascii_alphabetic());
    if !has_alpha {
        return false;
    }
    if s.contains('_')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return true;
    }
    // camelCase / PascalCase with embedded uppercase (not ALL_CAPS).
    if s.bytes().all(|b| b.is_ascii_alphabetic())
        && s.bytes().skip(1).any(|b| b.is_ascii_uppercase())
        && s.bytes().any(|b| b.is_ascii_lowercase())
    {
        return true;
    }
    // ALL_CAPS acronym length 2..=5 (keeps wrong-layout uppercase tokens convertible).
    if (2..=5).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_uppercase()) {
        return true;
    }
    false
}

pub fn overlaps_protected(range: Range, spans: &[ProtectedSpan]) -> bool {
    spans
        .iter()
        .any(|s| range.start < s.range.end && s.range.start < range.end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn covered(text: &str) -> Vec<String> {
        detect_protected(text)
            .iter()
            .filter_map(|s| s.range.slice(text).map(str::to_owned))
            .collect()
    }

    fn assert_spans_clean(text: &str) {
        let spans = detect_protected(text);
        let mut last = 0usize;
        for s in &spans {
            assert!(s.range.is_valid_for(text));
            assert!(s.range.start >= last, "overlap in {text}");
            last = s.range.end;
        }
    }

    #[test]
    fn detects_urls_emails_domains() {
        let text = "see https://example.com/a/b?x=1 and mail user@example.org at github.com";
        let c = covered(text);
        assert!(c.iter().any(|s| s == "https://example.com/a/b?x=1"));
        assert!(c.iter().any(|s| s == "user@example.org"));
        assert!(c.iter().any(|s| s == "github.com"));
        assert_spans_clean(text);
    }

    #[test]
    fn detects_ips_macs_versions_guids() {
        let text =
            "ip 192.168.1.1/24 mac 00:1A:2B:3C:4D:5E v1.2.3 123e4567-e89b-12d3-a456-426614174000";
        let c = covered(text);
        assert!(c.iter().any(|s| s == "192.168.1.1/24"));
        assert!(c.iter().any(|s| s == "00:1A:2B:3C:4D:5E"));
        assert!(c.iter().any(|s| s == "v1.2.3"));
        assert!(
            c.iter()
                .any(|s| s == "123e4567-e89b-12d3-a456-426614174000")
        );
    }

    #[test]
    fn detects_paths_flags_cmdlets() {
        let text = "Get-ADUser -Filter * -Properties LastLogonDate";
        let c = covered(text);
        assert!(c.iter().any(|s| s == "Get-ADUser"));
        assert!(c.iter().any(|s| s == "-Filter"));
        assert!(c.iter().any(|s| s == "-Properties"));
        assert!(c.iter().any(|s| s == "LastLogonDate"));
        let paths = "open /etc/nginx/nginx.conf and C:\\Users\\x and ./run.sh and config.yaml";
        let cp = covered(paths);
        assert!(cp.iter().any(|s| s == "/etc/nginx/nginx.conf"));
        assert!(cp.iter().any(|s| s == "C:\\Users\\x"));
        assert!(cp.iter().any(|s| s == "./run.sh"));
        assert!(cp.iter().any(|s| s == "config.yaml"));
    }

    #[test]
    fn russian_hyphenated_words_are_not_protected() {
        let text = "по-русски и что-то ещё";
        assert!(detect_protected(text).is_empty());
    }

    #[test]
    fn plain_prose_has_no_protected_spans() {
        let text = "Проверь настройки и перезапусти службу после обновления.";
        assert!(detect_protected(text).is_empty());
        let en = "Check the settings and restart the service after updating.";
        assert!(detect_protected(en).is_empty());
    }

    #[test]
    fn protects_acronyms_and_identifiers() {
        let text = "через VPN и API с Last_Log и camelCase";
        let c = covered(text);
        assert!(c.iter().any(|s| s == "VPN"));
        assert!(c.iter().any(|s| s == "API"));
        assert!(c.iter().any(|s| s == "Last_Log"));
        assert!(c.iter().any(|s| s == "camelCase"));
    }

    #[test]
    fn protects_code_blocks_and_sql() {
        let text = "run `config.yaml` then ```\nSELECT * FROM users;\n``` end";
        let c = covered(text);
        assert!(c.iter().any(|s| s == "`config.yaml`"));
        assert!(c.iter().any(|s| s.contains("SELECT * FROM users;")));
        let sql = "SELECT id FROM users WHERE active = 1";
        assert!(
            detect_protected(sql)
                .iter()
                .any(|s| s.kind == ProtectedKind::SqlOrStructured)
        );
    }

    #[test]
    fn json_and_tags_are_structured() {
        let text = "body {\"name\": \"x\", \"n\": 1} and <div class=\"a\">ok</div>";
        let spans = detect_protected(text);
        assert!(
            spans
                .iter()
                .any(|s| s.kind == ProtectedKind::SqlOrStructured
                    && s.range.slice(text).is_some_and(|x| x.contains("name")))
        );
        assert!(spans.iter().any(|s| {
            s.range
                .slice(text)
                .is_some_and(|x| x == "<div class=\"a\">")
        }));
    }

    #[test]
    fn russian_colon_sentence_not_yaml() {
        let text = "Проверь: всё работает нормально";
        // Cyrillic line, must not be YAML-protected.
        assert!(
            !detect_protected(text)
                .iter()
                .any(|s| s.kind == ProtectedKind::SqlOrStructured)
        );
    }
}
