-- Large source files, record constructors, list fields and iteration.
-- This is independent training data, not an official-suite fixture.
local path = os.tmpname()
local output = assert(io.open(path, "w"))
output:write("local records = {\n")
local size = 32768
for i = 1, size do
  output:write("key", i, " = ", i * 0.75, ",\n")
end
output:write("}\nlocal sequence = {\n")
for i = 1, size do
  output:write("\"item", i, "\", ", i * 0.25, ",\n")
end
output:write("}\nreturn records, sequence\n")
output:close()
local records, sequence = assert(loadfile(path))()
assert(os.remove(path))
assert(records.key1 == 0.75 and records["key" .. size] == size * 0.75)
assert(#sequence == size * 2 and sequence[1] == "item1" and sequence[#sequence] == size * 0.25)
local sum, count = 0, 0
for _, value in pairs(records) do sum = sum + value; count = count + 1 end
assert(count == size and sum == 0.75 * size * (size + 1) / 2)
print("large independent constructors OK")
