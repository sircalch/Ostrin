/* String methods, mirroring interpreter/strings.rs: ASCII whitespace and case mapping only,
 * `length` counts code points. Every result is a fresh malloc'd string (never freed, like the
 * rest of this backend's heap values). */
static char* ostrin_s_dup(const char* s, size_t n) {
    char* r = (char*)ostrin_alloc(n + 1);
    if (!r) OSTRIN_OOM();
    memcpy(r, s, n);
    r[n] = 0;
    return r;
}

static bool ostrin_s_space(char c) {
    return c == ' ' || c == '\t' || c == '\n' || c == '\f' || c == '\r';
}

/* Deterministic scan counters (not timing evidence); enabled with -DOSTRIN_SCAN_COUNTERS. */
#ifdef OSTRIN_SCAN_COUNTERS
static uint64_t ostrin_scan_length_calls = 0, ostrin_scan_length_bytes = 0;
static uint64_t ostrin_scan_offset_calls = 0, ostrin_scan_offset_steps = 0;
__attribute__((destructor)) static void ostrin_scan_report(void) {
    fprintf(stderr, "ostrin scans: {\"lengthCalls\":%llu,\"lengthBytes\":%llu,\"offsetCalls\":%llu,\"offsetSteps\":%llu}\n",
            (unsigned long long)ostrin_scan_length_calls, (unsigned long long)ostrin_scan_length_bytes,
            (unsigned long long)ostrin_scan_offset_calls, (unsigned long long)ostrin_scan_offset_steps);
}
#define OSTRIN_SCAN_COUNT(counter, n) ((counter) += (uint64_t)(n))
#else
#define OSTRIN_SCAN_COUNT(counter, n) ((void)0)
#endif

/* Cursor cache for long heap strings. Strings are immutable once created, so a cached code-point
 * count and (index -> byte offset) cursor stay valid until the allocation is freed, released or
 * reallocated; those paths call ostrin_str_cache_forget under the heap lock. Only registered heap
 * allocations of at least OSTRIN_STR_CACHE_MIN_BYTES are cached, so short temporaries never evict
 * the long input being parsed and literals/stack buffers (which have no lifetime hook) are never
 * cached. A cursor only moves forward: an index before the cursor rescans from the start. */
static int ostrin_s_cache_find(const char* s) {
#ifdef OSTRIN_NO_STR_CACHE /* measurement baseline: behave exactly like the uncached scans */
    (void)s;
    return -1;
#endif
    for (unsigned i = 0; i < OSTRIN_STR_CACHE_SLOTS; i++) {
        if (ostrin_str_cache[i].ptr == s) return (int)i;
    }
    return -1;
}

/* Caller holds the heap lock. cps < 0 and idx < 0 leave the stored values unchanged. */
static void ostrin_s_cache_store(const char* s, int64_t cps, int64_t idx, size_t off) {
#ifdef OSTRIN_NO_STR_CACHE
    (void)s; (void)cps; (void)idx; (void)off;
    return;
#endif
    if (!ostrin_table_link(s)) return;
    int slot = ostrin_s_cache_find(s);
    if (slot < 0) {
        slot = (int)(ostrin_str_cache_next++ % OSTRIN_STR_CACHE_SLOTS);
        ostrin_str_cache[slot].ptr = s;
        ostrin_str_cache[slot].cps = -1;
        ostrin_str_cache[slot].idx = 0;
        ostrin_str_cache[slot].off = 0;
    }
    if (cps >= 0) ostrin_str_cache[slot].cps = cps;
    if (idx >= 0) {
        ostrin_str_cache[slot].idx = idx;
        ostrin_str_cache[slot].off = off;
    }
}

static int64_t ostrin_s_length(const char* s) {
    OSTRIN_SCAN_COUNT(ostrin_scan_length_calls, 1);
    ostrin_heap_lock();
    int slot = ostrin_s_cache_find(s);
    if (slot >= 0 && ostrin_str_cache[slot].cps >= 0) {
        int64_t cached = ostrin_str_cache[slot].cps;
        ostrin_heap_unlock();
        return cached;
    }
    ostrin_heap_unlock();
    int64_t n = 0;
    size_t bytes = 0;
    for (; s[bytes]; bytes++) if (((unsigned char)s[bytes] & 0xC0) != 0x80) n++;
    OSTRIN_SCAN_COUNT(ostrin_scan_length_bytes, bytes);
    if (bytes >= OSTRIN_STR_CACHE_MIN_BYTES) {
        ostrin_heap_lock();
        ostrin_s_cache_store(s, n, -1, 0);
        ostrin_heap_unlock();
    }
    return n;
}

static size_t ostrin_s_utf8_width(unsigned char c) {
    if ((c & 0x80) == 0) return 1;
    if ((c & 0xE0) == 0xC0) return 2;
    if ((c & 0xF0) == 0xE0) return 3;
    if ((c & 0xF8) == 0xF0) return 4;
    OSTRIN_FAIL("invalid UTF-8 string");
}

static size_t ostrin_s_byte_offset(const char* s, int64_t index) {
    if (index < 0) OSTRIN_FAIL("string index out of bounds");
    OSTRIN_SCAN_COUNT(ostrin_scan_offset_calls, 1);
    int64_t i = 0;
    size_t offset = 0;
    ostrin_heap_lock();
    int slot = ostrin_s_cache_find(s);
    if (slot >= 0 && ostrin_str_cache[slot].idx <= index) {
        i = ostrin_str_cache[slot].idx;
        offset = ostrin_str_cache[slot].off;
    }
    ostrin_heap_unlock();
    for (; i < index; i++) {
        if (!s[offset]) OSTRIN_FAIL("string index out of bounds");
        OSTRIN_SCAN_COUNT(ostrin_scan_offset_steps, 1);
        offset += ostrin_s_utf8_width((unsigned char)s[offset]);
    }
    if (slot >= 0 || offset >= OSTRIN_STR_CACHE_MIN_BYTES) {
        ostrin_heap_lock();
        ostrin_s_cache_store(s, -1, index, offset);
        ostrin_heap_unlock();
    }
    return offset;
}

static const char* ostrin_s_char_at(const char* s, int64_t index) {
    size_t start = ostrin_s_byte_offset(s, index);
    if (!s[start]) OSTRIN_FAIL("string index out of bounds");
    return ostrin_s_dup(s + start, ostrin_s_utf8_width((unsigned char)s[start]));
}

static const char* ostrin_s_slice(const char* s, int64_t start, int64_t end) {
    if (end < start) OSTRIN_FAIL("string slice end precedes start");
    size_t first = ostrin_s_byte_offset(s, start);
    size_t last = ostrin_s_byte_offset(s, end);
    return ostrin_s_dup(s + first, last - first);
}

static int64_t ostrin_s_codepoint(const char* s) {
    if (!s || !s[0]) return -1;
    size_t width = ostrin_s_utf8_width((unsigned char)s[0]);
    if (s[width] != 0) return -1;
    uint32_t code = 0;
    if (width == 1) {
        code = (unsigned char)s[0];
    } else {
        unsigned char first = (unsigned char)s[0];
        code = first & ((1u << (8 - width - 1)) - 1u);
        for (size_t i = 1; i < width; i++) {
            unsigned char part = (unsigned char)s[i];
            if ((part & 0xC0) != 0x80) return -1;
            code = (code << 6) | (part & 0x3F);
        }
    }
    if (code > 0x10FFFF || (code >= 0xD800 && code <= 0xDFFF)) return -1;
    return (int64_t)code;
}

static const char* ostrin_s_from_codepoint(int64_t codepoint) {
    if (codepoint < 0 || codepoint > 0x10FFFF || (codepoint >= 0xD800 && codepoint <= 0xDFFF)) {
        OSTRIN_FAIL("invalid Unicode code point");
    }
    char bytes[4];
    size_t n = 0;
    if (codepoint <= 0x7F) {
        bytes[n++] = (char)codepoint;
    } else if (codepoint <= 0x7FF) {
        bytes[n++] = (char)(0xC0 | (codepoint >> 6));
        bytes[n++] = (char)(0x80 | (codepoint & 0x3F));
    } else if (codepoint <= 0xFFFF) {
        bytes[n++] = (char)(0xE0 | (codepoint >> 12));
        bytes[n++] = (char)(0x80 | ((codepoint >> 6) & 0x3F));
        bytes[n++] = (char)(0x80 | (codepoint & 0x3F));
    } else {
        bytes[n++] = (char)(0xF0 | (codepoint >> 18));
        bytes[n++] = (char)(0x80 | ((codepoint >> 12) & 0x3F));
        bytes[n++] = (char)(0x80 | ((codepoint >> 6) & 0x3F));
        bytes[n++] = (char)(0x80 | (codepoint & 0x3F));
    }
    return ostrin_s_dup(bytes, n);
}

static const char* ostrin_s_trim(const char* s) {
    while (*s && ostrin_s_space(*s)) s++;
    size_t n = strlen(s);
    while (n > 0 && ostrin_s_space(s[n - 1])) n--;
    return ostrin_s_dup(s, n);
}

static const char* ostrin_s_upper(const char* s) {
    size_t n = strlen(s);
    char* r = ostrin_s_dup(s, n);
    for (size_t i = 0; i < n; i++) if (r[i] >= 'a' && r[i] <= 'z') r[i] = (char)(r[i] - 32);
    return r;
}

static const char* ostrin_s_lower(const char* s) {
    size_t n = strlen(s);
    char* r = ostrin_s_dup(s, n);
    for (size_t i = 0; i < n; i++) if (r[i] >= 'A' && r[i] <= 'Z') r[i] = (char)(r[i] + 32);
    return r;
}

static bool ostrin_s_starts_with(const char* s, const char* p) {
    return strncmp(s, p, strlen(p)) == 0;
}

static bool ostrin_s_ends_with(const char* s, const char* p) {
    size_t n = strlen(s), m = strlen(p);
    return m <= n && memcmp(s + n - m, p, m) == 0;
}

static const char* ostrin_s_replace(const char* s, const char* from, const char* to) {
    size_t fl = strlen(from), tl = strlen(to);
    if (fl == 0) OSTRIN_FAIL("'replace' needs a non-empty pattern");
    size_t count = 0;
    for (const char* p = s; (p = strstr(p, from)); p += fl) count++;
    size_t n = strlen(s);
    char* r = (char*)ostrin_alloc(n + count * (tl > fl ? tl - fl : 0) + 1);
    if (!r) OSTRIN_OOM();
    char* w = r;
    const char* p = s;
    const char* q;
    while ((q = strstr(p, from))) {
        memcpy(w, p, (size_t)(q - p)); w += q - p;
        memcpy(w, to, tl); w += tl;
        p = q + fl;
    }
    strcpy(w, p);
    return r;
}

static const char* ostrin_s_format(const char* template, const char** values, int64_t count) {
    size_t length = 0;
    int64_t index = 0;
    for (size_t i = 0; template[i]; i++) {
        if (template[i] == '{' && template[i + 1] == '}') {
            if (index >= count) OSTRIN_FAIL("format needs a value for every '{}' placeholder");
            size_t value_length = strlen(values[index++]);
            if (length > SIZE_MAX - value_length) OSTRIN_OOM();
            length += value_length;
            i++;
        } else {
            if (length == SIZE_MAX) OSTRIN_OOM();
            length++;
        }
    }
    char* out = (char*)ostrin_alloc(length + 1);
    if (!out) OSTRIN_OOM();
    size_t written = 0;
    index = 0;
    for (size_t i = 0; template[i]; i++) {
        if (template[i] == '{' && template[i + 1] == '}') {
            const char* value = values[index++];
            size_t value_length = strlen(value);
            memcpy(out + written, value, value_length);
            written += value_length;
            i++;
        } else {
            out[written++] = template[i];
        }
    }
    out[written] = 0;
    return out;
}

static const char* ostrin_s_path_join(const char* left, const char* right) {
    size_t l = strlen(left), r = strlen(right);
    while (l > 0 && (left[l - 1] == '/' || left[l - 1] == '\\')) l--;
    size_t start = 0;
    while (start < r && (right[start] == '/' || right[start] == '\\')) start++;
    size_t n = l + (l > 0 && start < r ? 1 : 0) + (r - start);
    char* out = (char*)ostrin_alloc(n + 1);
    if (!out) OSTRIN_OOM();
    size_t p = 0;
    if (l > 0) { memcpy(out + p, left, l); p += l; }
    if (l > 0 && start < r) out[p++] = '/';
    if (start < r) { memcpy(out + p, right + start, r - start); p += r - start; }
    out[p] = 0;
    return out;
}

static const char** ostrin_s_split(const char* s, const char* sep, int64_t* out_n) {
    size_t sl = strlen(sep);
    if (sl == 0) OSTRIN_FAIL("'split' needs a non-empty separator");
    int64_t count = 1;
    for (const char* p = s; (p = strstr(p, sep)); p += sl) count++;
    const char** items = (const char**)ostrin_alloc(sizeof(char*) * (size_t)count);
    if (!items) OSTRIN_OOM();
    int64_t i = 0;
    const char* p = s;
    const char* q;
    while ((q = strstr(p, sep))) {
        items[i++] = ostrin_s_dup(p, (size_t)(q - p));
        p = q + sl;
    }
    items[i++] = ostrin_s_dup(p, strlen(p));
    *out_n = count;
    return items;
}

static const char** ostrin_s_lines(const char* s, int64_t* out_n) {
    int64_t count = 0;
    for (const char* p = s; *p; ) {
        const char* q = strchr(p, '\n');
        count++;
        if (!q) break;
        p = q + 1;
    }
    const char** items = (const char**)ostrin_alloc(sizeof(char*) * (size_t)(count > 0 ? count : 1));
    if (!items) OSTRIN_OOM();
    int64_t i = 0;
    for (const char* p = s; *p; ) {
        const char* q = strchr(p, '\n');
        size_t n = q ? (size_t)(q - p) : strlen(p);
        if (q && n > 0 && p[n - 1] == '\r') n--;
        items[i++] = ostrin_s_dup(p, n);
        if (!q) break;
        p = q + 1;
    }
    *out_n = count;
    return items;
}

/* One item per Unicode code point: a first byte and the continuation bytes (10xxxxxx) that follow it. A string read
 * from a file may not be valid UTF-8, so it is cut only where a first byte starts. */
static size_t ostrin_s_char_size(const char* p) {
    size_t n = 1;
    while (((unsigned char)p[n] & 0xC0) == 0x80) n++;
    return n;
}

/* The code point of the character at `p`, which has `n` bytes; U+FFFD for one that is not valid. */
static ostrin_char ostrin_s_char_at_bytes(const char* p, size_t n) {
    unsigned char first = (unsigned char)p[0];
    if (n == 1 && first < 0x80) return first;
    if (n < 2 || n > 4 || first < 0xC0) return 0xFFFD;
    ostrin_char c = first & (0x7Fu >> n);
    for (size_t i = 1; i < n; i++) c = (c << 6) | ((unsigned char)p[i] & 0x3F);
    return c <= 0x10FFFF ? c : 0xFFFD;
}

static ostrin_char* ostrin_s_chars(const char* s, int64_t* out_n) {
    size_t length = strlen(s);
    ostrin_char* items = (ostrin_char*)ostrin_alloc(sizeof(ostrin_char) * (length > 0 ? length : 1));
    if (!items) OSTRIN_OOM();
    int64_t count = 0;
    for (const char* p = s; *p; ) {
        if ((unsigned char)*p < 0x80 && ((unsigned char)p[1] & 0xC0) != 0x80) {
            items[count++] = (unsigned char)*p++;
            continue;
        }
        size_t n = ostrin_s_char_size(p);
        items[count++] = ostrin_s_char_at_bytes(p, n);
        p += n;
    }
    *out_n = count;
    return items;
}

static const char* ostrin_s_join_chars(const ostrin_char* items, int64_t n, const char* sep) {
    size_t sl = strlen(sep), total = 1;
    char text[5];
    for (int64_t i = 0; i < n; i++) total += ostrin_char_utf8(items[i], text) + (i ? sl : 0);
    char* r = (char*)ostrin_alloc(total);
    if (!r) OSTRIN_OOM();
    char* w = r;
    for (int64_t i = 0; i < n; i++) {
        if (i) { memcpy(w, sep, sl); w += sl; }
        size_t l = ostrin_char_utf8(items[i], text);
        memcpy(w, text, l); w += l;
    }
    *w = 0;
    return r;
}

static const char* ostrin_s_join(const char** items, int64_t n, const char* sep) {
    size_t sl = strlen(sep), total = 1;
    for (int64_t i = 0; i < n; i++) total += strlen(items[i]) + (i ? sl : 0);
    char* r = (char*)ostrin_alloc(total);
    if (!r) OSTRIN_OOM();
    char* w = r;
    for (int64_t i = 0; i < n; i++) {
        if (i) { memcpy(w, sep, sl); w += sl; }
        size_t l = strlen(items[i]);
        memcpy(w, items[i], l); w += l;
    }
    *w = 0;
    return r;
}

static bool ostrin_s_ieq(const char* s, const char* lower) {
    for (; *lower; s++, lower++) {
        char c = *s;
        if (c >= 'A' && c <= 'Z') c = (char)(c + 32);
        if (c != *lower) return false;
    }
    return *s == 0;
}

/* 0 = valid float literal (Rust's grammar), 1 = empty, 2 = invalid. */
static int ostrin_s_float_check(const char* s) {
    if (!*s) return 1;
    const char* p = s;
    if (*p == '+' || *p == '-') p++;
    if (ostrin_s_ieq(p, "inf") || ostrin_s_ieq(p, "infinity") || ostrin_s_ieq(p, "nan")) return 0;
    int digits = 0;
    while (*p >= '0' && *p <= '9') { p++; digits++; }
    if (*p == '.') {
        p++;
        while (*p >= '0' && *p <= '9') { p++; digits++; }
    }
    if (digits == 0) return 2;
    if (*p == 'e' || *p == 'E') {
        p++;
        if (*p == '+' || *p == '-') p++;
        int exp_digits = 0;
        while (*p >= '0' && *p <= '9') { p++; exp_digits++; }
        if (exp_digits == 0) return 2;
    }
    return *p == 0 ? 0 : 2;
}

/* `parse_csv`, mirroring `parse_csv` in interpreter/strings.rs. Returns the rows (each an array
 * of fields) with their counts. */
typedef struct { char* buf; size_t len, cap; } OstrinSBuf;
static void ostrin_sbuf_push(OstrinSBuf* b, char c) {
    if (b->len + 1 >= b->cap) {
        b->cap = b->cap ? b->cap * 2 : 16;
        b->buf = (char*)ostrin_realloc(b->buf, b->cap);
        if (!b->buf) OSTRIN_OOM();
    }
    b->buf[b->len++] = c;
}
static const char* ostrin_sbuf_take(OstrinSBuf* b) {
    char* r = ostrin_s_dup(b->buf ? b->buf : "", b->len);
    b->len = 0;
    return r;
}
typedef struct { const char** items; int64_t n, cap; } OstrinSRow;
static void ostrin_srow_push(OstrinSRow* r, const char* s) {
    if (r->n >= r->cap) {
        r->cap = r->cap ? r->cap * 2 : 4;
        r->items = (const char**)ostrin_realloc((void*)r->items, sizeof(char*) * (size_t)r->cap);
        if (!r->items) OSTRIN_OOM();
    }
    r->items[r->n++] = s;
}
static const char*** ostrin_s_csv(const char* s, int64_t* out_rows, int64_t** out_cols) {
    const char*** rows = NULL; int64_t* cols = NULL; int64_t nrows = 0, cap = 0;
    OstrinSRow row = {0}; OstrinSBuf field = {0};
    bool quoted = false, touched = false;
    for (const char* p = s; *p; p++) {
        char c = *p;
        if (quoted) {
            if (c == '"') {
                if (p[1] == '"') { ostrin_sbuf_push(&field, '"'); p++; } else quoted = false;
            } else ostrin_sbuf_push(&field, c);
            continue;
        }
        if (c == '"') { quoted = true; touched = true; }
        else if (c == ',') { ostrin_srow_push(&row, ostrin_sbuf_take(&field)); touched = true; }
        else if (c == '\r' && p[1] == '\n') { }
        else if (c == '\n') {
            if (touched) {
                ostrin_srow_push(&row, ostrin_sbuf_take(&field));
                if (nrows >= cap) {
                    cap = cap ? cap * 2 : 8;
                    rows = (const char***)ostrin_realloc((void*)rows, sizeof(void*) * (size_t)cap);
                    cols = (int64_t*)ostrin_realloc(cols, sizeof(int64_t) * (size_t)cap);
                    if (!rows || !cols) OSTRIN_OOM();
                }
                rows[nrows] = row.items; cols[nrows] = row.n; nrows++;
                row.items = NULL; row.n = 0; row.cap = 0;
            }
            touched = false;
        } else { ostrin_sbuf_push(&field, c); touched = true; }
    }
    if (touched) {
        ostrin_srow_push(&row, ostrin_sbuf_take(&field));
        if (nrows >= cap) {
            cap = cap ? cap * 2 : 8;
            rows = (const char***)ostrin_realloc((void*)rows, sizeof(void*) * (size_t)cap);
            cols = (int64_t*)ostrin_realloc(cols, sizeof(int64_t) * (size_t)cap);
            if (!rows || !cols) OSTRIN_OOM();
        }
        rows[nrows] = row.items; cols[nrows] = row.n; nrows++;
    }
    ostrin_free(field.buf);
    *out_rows = nrows; *out_cols = cols;
    return rows;
}
