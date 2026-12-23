#!/usr/bin/python3 -I
# SPDX-License-Identifier: GPL-3.0-or-later
"""Applies the libkqueue patch in this folder to a runtime that is already built.

    fix-runtime.py <libsystem_kernel.dylib>

Only the build with the SHA-256 below is changed; one already changed is left alone."""
import hashlib
import os
import struct
import sys

BEFORE = "123e72c9d1d8bbc220c41dee335a5345a4723bfd11c0b811bf89f806b111d21f"
AFTER = "4273aab79686690d44e618c514e8a4ebaf2a1c19ee767d03f07a764d78940138"
NULL_TEXT = 0xD045A
DUMPS = (0x2FBB0, 0x33B40)  # epoll_event_dump, inotify_mask_dump

path = sys.argv[1]
data = bytearray(open(path, "rb").read())
found = hashlib.sha256(data).hexdigest()
if found == AFTER:
    sys.exit(0)
if found != BEFORE:
    sys.exit(f"{path}: not the build this patch is for; build the runtime with the source patch")
for start in DUMPS:
    # lea rax, "(null)"; ret
    data[start:start + 8] = b"\x48\x8d\x05" + struct.pack("<i", NULL_TEXT - start - 7) + b"\xc3"
if hashlib.sha256(data).hexdigest() != AFTER:
    sys.exit(f"{path}: unexpected result, left unchanged")
# a new file, so that an interruption cannot leave half of one
temporary = path + ".new"
with open(temporary, "wb") as f:
    f.write(data)
os.chmod(temporary, os.stat(path).st_mode & 0o777)
os.replace(temporary, path)
