# TODO before 1.0.0

## Fix

- The WASI `archive-export` configuration still encounters pre-existing unrelated errors: a 32-bit overflow in an 8 GiB constant and ungated non-WASI reader-pool imports. The new LZMA/ZIP code compiled before those errors. Unrelated worktree files and generated benchmark artifacts were left untouched.
