pub use pointer_gesture_recognition::PatternValidation;
use pointer_gesture_recognition::{Direction, Matcher, validate_pattern, validate_pattern_length};

const INVALID_PATTERN_BUFFER: PatternValidation = PatternValidation {
    code: 5,
    index: u32::MAX,
};

#[repr(C)]
pub struct Lookup {
    pub(crate) present: u32,
    pub(crate) value: u64,
}
impl Lookup {
    fn from_option(value: Option<u64>) -> Self {
        Self {
            present: u32::from(value.is_some()),
            value: value.unwrap_or(0),
        }
    }
}

// The caller keeps the buffer readable and stable during the call.
unsafe fn pattern_input<'a>(
    data: *const u32,
    count: usize,
) -> Result<&'a [Direction], PatternValidation> {
    validate_pattern_length(count)?;
    if data.is_null() || !data.is_aligned() {
        return Err(INVALID_PATTERN_BUFFER);
    }
    let codes = unsafe { std::slice::from_raw_parts(data, count) };
    Direction::try_from_codes(codes).map_err(PatternValidation::invalid_direction)
}

/// # Safety
/// A non-null aligned buffer must be readable and stable for count elements.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_pattern_validate(
    data: *const u32,
    count: usize,
) -> PatternValidation {
    unsafe { pattern_input(data, count) }
        .and_then(|pattern| validate_pattern(pattern).map_err(Into::into))
        .into()
}

/// Allocate an owned matcher. Cloning shares its immutable trie in O(1).
/// Reads may run concurrently. Mutation requires an exclusive handle and copies
/// shared storage. Destroy each owned handle once.
#[unsafe(no_mangle)]
pub extern "C" fn pointer_gesture_recognition_matcher_create() -> *mut Matcher {
    Box::into_raw(Box::new(Matcher::default()))
}

/// # Safety
/// The matcher is live and immutable during this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_matcher_clone(
    matcher: *const Matcher,
) -> *mut Matcher {
    Box::into_raw(Box::new(unsafe { &*matcher }.clone()))
}

/// # Safety
/// The matcher is null or an exclusively owned live handle, destroyed once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_matcher_destroy(matcher: *mut Matcher) {
    if !matcher.is_null() {
        drop(unsafe { Box::from_raw(matcher) });
    }
}

#[repr(C)]
pub struct MatcherRegistration {
    pub validation: PatternValidation,
    /// Assigned identifier on success. Zero can be a valid identifier.
    pub value: u64,
}

/// Validate and register an exact pattern, returning its assigned identifier.
/// A nonzero keep_existing preserves a registered identifier. Zero replaces it
/// with value. Invalid input leaves the matcher unchanged.
///
/// # Safety
/// The matcher is live and exclusively accessed. The buffer is readable for count elements.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_matcher_register(
    matcher: *mut Matcher,
    data: *const u32,
    count: usize,
    value: u64,
    keep_existing: u32,
) -> MatcherRegistration {
    let result = unsafe { pattern_input(data, count) }.and_then(|pattern| {
        let matcher = unsafe { &mut *matcher };
        if keep_existing != 0 {
            matcher
                .register_if_absent(pattern, value)
                .map_err(Into::into)
        } else {
            matcher
                .register(pattern, value)
                .map(|()| value)
                .map_err(Into::into)
        }
    });
    match result {
        Ok(value) => MatcherRegistration {
            validation: Ok(()).into(),
            value,
        },
        Err(validation) => MatcherRegistration {
            validation,
            value: 0,
        },
    }
}

/// # Safety
/// The matcher is live/immutable. The buffer is readable for count elements.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_matcher_match(
    matcher: *const Matcher,
    data: *const u32,
    count: usize,
) -> Lookup {
    Lookup::from_option(
        unsafe { pattern_input(data, count) }
            .ok()
            .and_then(|pattern| unsafe { &*matcher }.match_pattern(pattern)),
    )
}

/// # Safety
/// The matcher is live and immutable during this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_matcher_is_empty(
    matcher: *const Matcher,
) -> u32 {
    u32::from(unsafe { &*matcher }.is_empty())
}

/// Remove an exact registration. Missing/invalid patterns return present=0.
///
/// # Safety
/// The matcher is live/exclusive. The pattern buffer is readable during this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_matcher_remove(
    matcher: *mut Matcher,
    data: *const u32,
    count: usize,
) -> Lookup {
    Lookup::from_option(
        unsafe { pattern_input(data, count) }
            .ok()
            .and_then(|pattern| unsafe { &mut *matcher }.remove(pattern)),
    )
}

/// Clear mutable registrations. Captured matcher and engine snapshots remain valid.
///
/// # Safety
/// The matcher is live and exclusively accessed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_matcher_clear(matcher: *mut Matcher) {
    unsafe { &mut *matcher }.clear();
}

/// One edit addresses a span in the batch's direction-code buffer. Kind 0 removes
/// the pattern. Kind 1 registers it with value as the proposed identifier.
/// An existing registration keeps its identifier.
#[repr(C)]
pub struct MatcherEdit {
    pub offset: usize,
    pub count: usize,
    pub kind: u32,
    pub value: u64,
}

/// A registration returns its assigned identifier. A removal returns the old
/// identifier when present. Invalid edits return an absent lookup and a validation
/// error. Code 5 covers an invalid span and code 6 an unsupported edit kind.
#[repr(C)]
pub struct MatcherEditResult {
    pub validation: PatternValidation,
    pub entry: Lookup,
}

fn apply_edit(
    matcher: &mut Matcher,
    edit: &MatcherEdit,
    directions: &[u32],
) -> Result<Option<u64>, PatternValidation> {
    validate_pattern_length(edit.count)?;
    let codes = edit
        .offset
        .checked_add(edit.count)
        .and_then(|end| directions.get(edit.offset..end))
        .ok_or(INVALID_PATTERN_BUFFER)?;
    let pattern = Direction::try_from_codes(codes).map_err(PatternValidation::invalid_direction)?;
    match edit.kind {
        0 => {
            validate_pattern(pattern)?;
            Ok(matcher.remove(pattern))
        }
        1 => Ok(Some(matcher.register_if_absent(pattern, edit.value)?)),
        _ => Err(PatternValidation {
            code: 6,
            index: u32::MAX,
        }),
    }
}

/// Apply edits in order and write one result per edit to the caller's buffer.
/// Each invalid edit leaves the matcher unchanged for that edit. Returns 0 for
/// invalid batch buffers before any mutation. Returns 1 when results were written,
/// including when the edit count is zero. Direction and edit counts of zero allow
/// their buffer pointers to be null.
///
/// # Safety
/// The matcher is live and exclusive. The input buffers are readable for their
/// declared element counts. Results has writable space for edit_count elements,
/// disjoint from the input and matcher storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pointer_gesture_recognition_matcher_apply(
    matcher: *mut Matcher,
    directions: *const u32,
    direction_count: usize,
    edits: *const MatcherEdit,
    edit_count: usize,
    results: *mut MatcherEditResult,
) -> u32 {
    if edit_count == 0 {
        return 1;
    }
    if edits.is_null()
        || !edits.is_aligned()
        || results.is_null()
        || !results.is_aligned()
        || edit_count > isize::MAX as usize / size_of::<MatcherEdit>()
        || edit_count > isize::MAX as usize / size_of::<MatcherEditResult>()
        || direction_count > isize::MAX as usize / size_of::<u32>()
        || (direction_count != 0 && (directions.is_null() || !directions.is_aligned()))
    {
        return 0;
    }
    let directions = if direction_count == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(directions, direction_count) }
    };
    let edits = unsafe { std::slice::from_raw_parts(edits, edit_count) };
    let matcher = unsafe { &mut *matcher };
    for (index, edit) in edits.iter().enumerate() {
        let (validation, value) = match apply_edit(matcher, edit, directions) {
            Ok(value) => (Ok(()).into(), value),
            Err(error) => (error, None),
        };
        unsafe {
            results.add(index).write(MatcherEditResult {
                validation,
                entry: Lookup::from_option(value),
            });
        }
    }
    1
}
