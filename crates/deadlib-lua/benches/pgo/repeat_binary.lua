local bytes = assert(string.rep("\0\255", 2 ^ 24))
assert(#bytes == 2 ^ 25 and bytes:byte(1) == 0 and bytes:byte(-1) == 255)
