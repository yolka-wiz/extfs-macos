/*
 * extfs.h — read-only ext2/ext3/ext4 C ABI for the extfs core.
 *
 * This is the single FFI surface used by the Swift (FSKit) and FUSE adapters.
 * It is intentionally narrow: an opaque handle is opened over a caller-provided
 * random-access block device (extfs_block_ops), then queried with a handful of
 * POSIX-flavoured operations.
 *
 * CONVENTION
 * ----------
 * Every function that reports errors returns either 0 (OK) or a NEGATIVE
 * value taken from extfs_error_t. Positive values are NOT error codes and
 * carry operation-specific meaning (e.g. extfs_readdir returns 1 when the
 * application callback asked to stop early).
 *
 * FUNCTION POINTERS
 * -----------------
 * The block device is described by a extfs_block_ops vtable. The adapter
 * supplies its own functions and context:
 *   * len — total device length in bytes.
 *   * logical_sector_size — sector size the device expects (informational;
 *     the core works at byte granularity and currently ignores this).
 *   * read_at — read exactly n bytes at offset into dst; MUST return 0 on
 *     success, nonzero on any failure. On failure it must leave dst untouched.
 *
 * NOTE ON PANIC SAFETY
 * --------------------
 * Rust panics inside the core are always caught at this boundary and reported
 * as EXTFS_EPANIC (or a mapped negative code) — a panic in the core will NEVER
 * unwind across the C ABI. All functions below are safe to call from C.
 *
 * IMPORTANT BUILD REQUIREMENT: this guarantee holds ONLY when extfs-capi is
 * compiled with `panic = "unwind"` (Rust's default). The enclosing workspace
 * sets `[profile.release] panic = "abort"` for its CLI binaries — that must
 * NOT be inherited by the shippable FFI artifact. Under `panic=abort`,
 * catch_unwind cannot contain a panic and it aborts the whole hosting process.
 * Cargo does not allow per-package panic profiles, so build the FFI library
 * with `RUSTFLAGS="-C panic=unwind"` (or a dedicated build script). Verify the
 * shipped artifact's panic strategy before release.
 *
 * OWNERSHIP
 * ---------
 * extfs_open COPIES the extfs_block_ops struct it is handed. The caller is
 * free to release/free the ops struct itself immediately after extfs_open
 * returns. However, the caller retains ownership of the `ctx` pointer stored
 * inside ops: the vtable functions are invoked with it for the lifetime of the
 * handle, so `ctx` (and whatever it points to) MUST remain valid and unchanged
 * until extfs_close has been called. extfs_close frees the handle and its copy
 * of the ops struct, but never frees `ctx`.
 *
 * The returned extfs_handle is opaque; never dereference it from C.
 */
#ifndef EXTFS_H
#define EXTFS_H

#include <stddef.h>
#include <stdint.h>
#include <sys/types.h> /* ssize_t */

#ifdef __cplusplus
extern "C" {
#endif

/* Opaque opened-filesystem handle. */
typedef struct extfs_handle extfs_handle;

/* Result/error codes. 0 = OK; negative = error; positive = operation-specific. */
typedef enum extfs_error_t {
    EXTFS_OK             = 0,
    EXTFS_EIO            = -1, /* underlying block-device I/O failed */
    EXTFS_ECORRUPT       = -2, /* on-disk structure corrupt / invariant violated */
    EXTFS_EUNSUPPORTED   = -3, /* unsupported on-disk feature */
    EXTFS_ENOENT         = -4, /* not found */
    EXTFS_ENOTDIR        = -5, /* not a directory */
    EXTFS_EISDIR         = -6, /* is a directory */
    EXTFS_EPERM          = -7, /* permission denied by mode/policy */
    EXTFS_EROFS          = -8, /* read-only operation attempted */
    EXTFS_EINVAL         = -9, /* invalid name / argument */
    EXTFS_EOVERFLOW      = -10,/* checked arithmetic/offset overflow */
    EXTFS_ENOTRECOVERABLE = -11, /* journal recovery required */
    EXTFS_ENOTEXT        = -12, /* not an ext2/ext3/ext4 filesystem */
    EXTFS_EPANIC         = -13 /* a Rust panic was contained at the boundary */
} extfs_error_t;

/* Random-access block-device vtable. Read-only. See OWNERSHIP above. */
typedef struct extfs_block_ops {
    /* Total device length in bytes. */
    uint64_t (*len)(void *ctx);
    /* Informational sector size in bytes (currently unused by the core). */
    uint32_t (*logical_sector_size)(void *ctx);
    /* Read exactly n bytes at offset into dst; return 0 on success, nonzero on
     * failure. MUST NOT partially mutate dst on failure. */
    int (*read_at)(void *ctx, uint64_t offset, uint8_t *dst, size_t n);
    /* Caller-owned context passed to every vtable call. */
    void *ctx;
} extfs_block_ops;

/* POSIX-like stat snapshot (all fields are fixed-width integers). */
typedef struct extfs_stat {
    uint64_t ino;
    uint32_t mode;   /* permission + file-type bits (e.g. S_IFDIR|0755) */
    uint32_t nlink;
    uint32_t uid;
    uint32_t gid;
    uint64_t size;   /* bytes */
    uint64_t blocks; /* 512-byte units */
    int64_t  atime;
    int64_t  mtime;
    int64_t  ctime;
} extfs_stat;

/* Directory entry passed to the extfs_readdir callback. `name` is NOT
 * NUL-terminated; read exactly `name_len` bytes. */
typedef struct extfs_dirent {
    uint64_t ino;
    uint8_t  file_type; /* ext on-disk d_type: 1 reg, 2 dir, 7 symlink, ... */
    const uint8_t *name;
    size_t   name_len;
} extfs_dirent;

/* readdir callback; return 0 to continue, nonzero to stop iteration. */
typedef int (*extfs_dirent_cb)(const extfs_dirent *ent, void *ctx);

/*
 * Open a filesystem over `ops`. Copies `ops` (but not `ctx` — see OWNERSHIP).
 * Returns NULL on failure (e.g. not an ext filesystem, corrupted superblock).
 * The size is read from ops->len.
 */
extfs_handle *extfs_open(const extfs_block_ops *ops);

/* Release a handle obtained from extfs_open. No-op on NULL. Never frees ctx. */
void extfs_close(extfs_handle *handle);

/* Stat an inode. Returns 0 on success, negative extfs_error_t on failure. */
int extfs_stat_inode(extfs_handle *handle, uint64_t ino, extfs_stat *out);

/* Look up `name` (name_len raw bytes, not NUL-terminated) in parent dir;
 * writes the found inode to *ino. Returns 0 on success, negative on failure. */
int extfs_lookup(extfs_handle *handle, uint64_t parent,
                 const uint8_t *name, size_t name_len, uint64_t *ino);

/* Enumerate a directory. Calls cb(ent, cb_ctx) for each entry. Returns 0 when
 * the whole directory was enumerated, 1 if cb requested an early stop, or a
 * negative extfs_error_t on failure. */
int extfs_readdir(extfs_handle *handle, uint64_t ino,
                  extfs_dirent_cb cb, void *cb_ctx);

/* Read up to len bytes of file `ino` at `offset` into buf; returns the number
 * of bytes read (>= 0), or a negative extfs_error_t on failure. Stops early at
 * end of file. */
ssize_t extfs_read(extfs_handle *handle, uint64_t ino, uint64_t offset,
                   void *buf, size_t len);

/* Read the target of symlink `ino` into buf (buf_len bytes). Returns the
 * number of bytes written (>= 0), or a negative extfs_error_t on failure. */
ssize_t extfs_readlink(extfs_handle *handle, uint64_t ino,
                       void *buf, size_t buf_len);

#ifdef __cplusplus
} /* extern "C" */
#endif

#endif /* EXTFS_H */
