use deadlib_lua::{Vm, compile};

#[test]
fn files_require_owned_rust_streams_and_retain_closed_file_behavior() {
    let mut vm = Vm::new();
    let value = vm.new_userdata(std::mem::size_of::<usize>());
    vm.set_global(b"file", value).unwrap();
    vm.execute(
        &compile(
            br#"
assert(io.type(file)==nil)
debug.setmetatable(file,debug.getregistry()['FILE*'])
-- A raw userdata payload is no longer interpreted as a C FILE**. Copying
-- the metatable must not manufacture ownership of a Rust stream.
assert(io.type(file)==nil)
local ok,err=pcall(file.read,file)
assert(not ok and err:find('FILE* expected',1,true))
debug.setmetatable(file,nil)
file=assert(io.tmpfile())
assert(io.type(file)=='file')
assert(file:close())
assert(io.type(file)=='closed file'and tostring(file)=='file (closed)')
for _,name in ipairs{'close','read','write','flush','seek','setvbuf','lines'}do
  local ok,err=pcall(file[name],file)
  assert(not ok and err:find('attempt to use a closed file',1,true))
end
assert(select('#',getmetatable(file).__gc(file))==0)
file=nil;collectgarbage();collectgarbage()
"#,
        )
        .unwrap(),
    )
    .unwrap();
}

#[test]
fn file_finalization_preserves_close_lookup_and_buffered_output() {
    let mut vm = Vm::new();
    vm.execute(
        &compile(
            br#"
collectgarbage('stop')
local path = os.tmpname()
local writer = assert(io.open(path, 'w'))
assert(writer:write('initial'))
assert(writer:close())

-- Warm the C close body and its stack before collecting more files.
for i = 1, 3 do
    local file = assert(io.open(path, 'r'))
    assert(file:close())
end
local weak = setmetatable({}, {__mode='k'})
local looked_up = 0
do
    local ordinary = assert(io.open(path, 'r'))
    local inherited = assert(io.open(path, 'r'))
    local buffered = assert(io.open(path, 'a'))
    weak[ordinary], weak[inherited], weak[buffered] = 'ordinary', 'inherited', 'buffered'
    local close = debug.getfenv(inherited).__close
    debug.setfenv(inherited, setmetatable({}, {__index = function(_, key)
        assert(key == '__close')
        looked_up = looked_up + 1
        return close
    end}))
    assert(buffered:write('-written'))
end
collectgarbage()
assert(looked_up == 1)
local count = 0
for file in pairs(weak) do
    assert(io.type(file) == 'closed file')
    count = count + 1
end
assert(count == 3)
local input = assert(io.open(path, 'r'))
assert(input:read('*a') == 'initial-written')
assert(input:close() and os.remove(path))
"#,
        )
        .unwrap(),
    )
    .unwrap();
}
