-- Exercise nested, resumable string-producing traversal independently of the suite.
local function branch(depth, first)
  if depth == 0 then return first end
  local children = {}
  for i = 1, 3 do children[i] = branch(depth - 1, first * 3 + i) end
  return children
end
local function visit(node, path)
  if type(node) == "table" then
    for i, child in ipairs(node) do visit(child, path .. "/" .. i) end
  else
    coroutine.yield(path, node)
  end
end
local root = branch(5, 0)
local total, count = 0, 0
for pass = 1, 12 do
  local seen = 0
  for path, number in coroutine.wrap(function() visit(root, "") end) do
    assert(#path == 10 and type(number) == "number")
    seen = seen + 1
    total = total + number
  end
  assert(seen == 243)
  count = count + seen
end
assert(count == 2916 and total > count)
print("independent coroutine traversal OK")
