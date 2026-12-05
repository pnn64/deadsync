-- Exercise file-based module discovery and cached imports in an isolated directory.
local stem = "pgo_pipeline_module_"
local original_path = package.path
package.path = "./?.lua"
for i = 1, 12 do
  local path = stem .. i .. ".lua"
  local file = assert(io.open(path, "w"))
  assert(file:write("local bias = ", i, "\nreturn { apply = function(x) return x + bias end }\n"))
  assert(file:close())
end
local total = 0
for pass = 1, 6 do
  for i = 1, 12 do
    local name = stem .. i
    local component = require(name)
    assert(require(name) == component)
    total = total + component.apply(pass)
    if pass % 2 == 0 then package.loaded[name] = nil end
  end
end
assert(total == 6 * 78 + 12 * 21)
for i = 1, 12 do
  package.loaded[stem .. i] = nil
  assert(os.remove(stem .. i .. ".lua"))
end
package.path = original_path
print("independent package pipeline OK")
