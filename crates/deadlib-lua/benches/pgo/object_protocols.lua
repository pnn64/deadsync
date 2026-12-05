-- Exercise ordinary object protocols and collections of transient graphs.
local methods = { factor = 3 }
function methods:scaled() return self.value * self.factor end
local mt = {
  __index = methods,
  __newindex = function(t, key, value)
    rawset(t, key, value + 1)
  end,
  __add = function(a, b) return a.value + b.value end,
  __call = function(t, v) return t.value * v end,
  __tostring = function(t) return "object:" .. t.value end,
}
local total = 0
for pass = 1, 16 do
  local objects = {}
  for i = 1, 96 do
    local object = setmetatable({}, mt)
    object.value = i
    object.peer = i
    assert(object:scaled() == (i + 1) * 3)
    assert(object(2) == (i + 1) * 2)
    assert(tostring(object) == "object:" .. (i + 1))
    objects[i] = object
  end
  for i = 2, #objects do
    total = total + (objects[i] + objects[i-1])
  end
  objects = nil
  collectgarbage("collect")
end
assert(total == 16 * (96 - 1) * 99)
print("independent object protocols OK")
