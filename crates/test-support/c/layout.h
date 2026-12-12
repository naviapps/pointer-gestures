#define CHECK_SIZE(type, size) _Static_assert(sizeof(type) == size, #type " size")

#define CHECK_LAYOUT(type, size, alignment)                                                        \
    CHECK_SIZE(type, size);                                                                        \
    _Static_assert(_Alignof(type) == alignment, #type " alignment")

#define CHECK_OFFSET(type, member, offset)                                                         \
    _Static_assert(offsetof(type, member) == offset, #type "." #member " offset")
