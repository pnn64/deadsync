use deadlib_lua::{Value, Vm, compile};

// A configured budget retains ordinary native dispatch without changing hook
// scheduling. These short programs cannot exhaust the reference's budget.
fn check_both(source: &[u8]) {
    let program = compile(source).unwrap();
    for ordinary in [false, true] {
        let mut vm = Vm::new();
        if ordinary {
            vm.set_instruction_limit(Some(u64::MAX));
        }
        assert_eq!(vm.execute(&program).unwrap(), [Value::Number(42.)]);
    }
}

#[test]
fn successful_assert_preserves_aliases_open_results_and_tail_results() {
    check_both(
        br#"
local function pack(...) return {n=select('#',...),...} end
local function tail(...) return assert(...) end
local t={};local f=function()end;local nan=0/0
for _,value in ipairs{true,0,'',t,f,nan} do
 local a,b,c=assert(value,nil,55)
 assert((a==value or a~=a and value~=value) and b==nil and c==55)
 local result=pack(assert(value,nil,t,f,nan))
 assert(result.n==5 and result[2]==nil and result[3]==t and result[4]==f)
 assert(result[5]~=result[5])
end
local result=pack(tail(t,nil,f))
assert(result.n==3 and result[1]==t and result[2]==nil and result[3]==f)
local callable=setmetatable({},{__call=assert})
local a,b=callable('extra')
assert(a==callable and b=='extra')
local co=coroutine.create(function() return tail(true,nil,5) end)
local ok,a,b,c=coroutine.resume(co)
assert(ok and a==true and b==nil and c==5)
return 42
"#,
    );
}

#[test]
fn next_preserves_keys_deleted_controls_and_captured_iterator_identity() {
    check_both(
        br#"
local object={};local fn=function()end
local t={[false]=91,[object]=object,[fn]=fn,['a\0b']=92}
for i=1,129 do t[i]=i end
local seen={};local key=nil;local n=0
while true do
 local value;key,value=next(t,key)
 if key==nil then break end
 assert(not seen[key]);seen[key]=true;n=n+1
 if key==object or key==fn then assert(value==key) end
 t[key]=nil
 collectgarbage()
end
assert(n==133 and next(t)==nil)
local hash={first=1,second=2}
local dead=next(hash);hash[dead]=nil
for i=1,500 do hash['new'..i]=i end
local ok,err=pcall(next,hash,dead)
assert(not ok and string.find(err,"invalid key to 'next'",1,true))
local saved=next
next=function()error('replaced next must not be called by pairs')end
local sum=0
for key,value in pairs{4,5,6} do sum=sum+value end
next=saved
assert(sum==15)
local callable=setmetatable({7,8},{__call=next})
local a,b=callable(nil)
assert(a==1 and b==7)
a,b=next(callable,1,'ignored',false)
assert(a==2 and b==8)
a,b=next(callable,2)
assert(a==nil and b==nil)
return 42
"#,
    );
}

#[test]
fn ipairs_step_preserves_raw_lookup_zero_results_and_hooks() {
    check_both(
        br#"
local t=setmetatable({false,'two',[4]='later',[0]='zero',[-2147483648]='lowest'}, {
  __index=function() error('unexpected metamethod') end,
})
local step,state,initial=ipairs(t)
assert(state==t and initial==0)
local k,v=step(t,'0')
assert(k==1 and v==false)
k,v=step(t,-1)
assert(k==0 and v=='zero')
k,v=step(t,2147483647,'ignored')
assert(k==-2147483648 and v=='lowest')
assert(select('#',step(t,2))==0 and not pcall(step,t) and not pcall(step,{},false))
local seen=0
for index,value in ipairs(t) do
  assert(index==seen+1 and value==rawget(t,index))
  seen=index
end
assert(seen==2)
local calls,returns=0,0
debug.sethook(function(event)
  if debug.getinfo(2,'f').func==step then
    if event=='call' then calls=calls+1 elseif event=='return' then returns=returns+1 end
  end
end,'cr')
local first,value=step(t,0)
local exhausted=select('#',step(t,2))
debug.sethook()
assert(first==1 and value==false and exhausted==0 and calls==2 and returns==2)
return 42
"#,
    );
}

#[test]
fn select_preserves_count_markers_ranges_errors_and_call_hooks() {
    check_both(
        br#"
local f,object=select,{}
local a,b,c=f(-3,99,object,nil,false)
assert(a==object and b==nil and c==false)
assert(f('#\0args',object,nil,false)==3 and f('#')==0)
assert(f('#',f(100,object))==0 and f('#',f(1))==0)
assert(f('2',0,object)==object and f(1.9,object)==object)
for _,invalid in ipairs{0,-5,'x',false,0/0,1/0} do
  assert(not pcall(f,invalid,1))
end
assert(not pcall(f))
local function tail(...) return f(2,...) end
assert(f('#',tail(0,nil,object))==2 and f(2,tail(0,nil,object))==object)
local calls,returns=0,0
debug.sethook(function(event)
  if debug.getinfo(2,'f').func==f then
    if event=='call' then calls=calls+1 elseif event=='return' then returns=returns+1 end
  end
end,'cr')
local first,second,third=f(-3,99,object,nil,false)
local count=f('#args',object,nil,false)
debug.sethook()
assert(first==object and second==nil and third==false and count==3 and calls==2 and returns==2)
return 42
"#,
    );
}

#[test]
fn invalid_native_calls_keep_diagnostics_error_objects_and_vm_reuse() {
    for source in [
        b"\nassert()".as_slice(),
        b"\nassert(false)",
        b"\nassert(nil,'custom error')",
        b"\nassert(false,{})",
        b"\nnext(42,nil)",
        b"\nnext({},'missing')",
        b"\nnext({},0/0)",
        b"\nnext({},{},'ignored')",
    ] {
        let program = compile(source).unwrap();
        let mut results = Vec::new();
        for ordinary in [false, true] {
            let mut vm = Vm::new();
            if ordinary {
                vm.set_instruction_limit(Some(u64::MAX));
            }
            let error = vm.execute(&program).unwrap_err();
            let object = error.value().map(|value| {
                let Value::String(id) = value else {
                    panic!("native diagnostic is a string")
                };
                vm.string_bytes(id).unwrap().to_vec()
            });
            results.push((
                error.kind(),
                error.line(),
                error.message_bytes().to_vec(),
                object,
            ));
            assert_eq!(
                vm.execute(&compile(b"return 42").unwrap()).unwrap(),
                [Value::Number(42.)]
            );
        }
        assert_eq!(results[0], results[1], "{source:?}");
    }
}

#[test]
fn call_hooks_still_receive_native_assert_and_next_activations() {
    let source = br#"
local check,advance=assert,next
local ac,ar,nc,nr=0,0,0,0
debug.sethook(function(event)
 local info=debug.getinfo(2,'f')
 if info.func==check then
  if event=='call' then ac=ac+1 elseif event=='return' then ar=ar+1 end
 elseif info.func==advance then
  if event=='call' then nc=nc+1 elseif event=='return' then nr=nr+1 end
 end
end,'cr')
local a,b=check(42,43)
local k,v=advance({44},nil)
debug.sethook()
check(a==42 and b==43 and k==1 and v==44)
check(ac==1 and ar==1 and nc==1 and nr==1)
return 42
"#;
    let mut vm = Vm::new();
    assert_eq!(
        vm.execute(&compile(source).unwrap()).unwrap(),
        [Value::Number(42.)]
    );
}

#[test]
fn scalar_math_keeps_numeric_results_and_observable_calls() {
    check_both(
        br#"
local abs,floor,ceil,sqrt,mod=math.abs,math.floor,math.ceil,math.sqrt,math.mod
local negzero=-1/math.huge
local a,b,c=abs(-7),floor(-7.5),ceil(-7.5)
local d,e=sqrt(9),mod(-7,3)
assert(a==7 and b==-8 and c==-7 and d==3 and e==-1)
local signed=mod(negzero,3)
assert(1/signed==-math.huge and 1/abs(negzero)==math.huge)
local nan=sqrt(-1)
assert(nan~=nan)
local implicit=floor('4.5')
local ignored=mod(8,3,'extra argument')
local open,count=select('#',floor(18.75)),select('#',mod(8,3))
assert(implicit==4 and ignored==2 and open==1 and count==1)
assert(not pcall(floor,{}) and not pcall(mod,1))
local calls,returns=0,0
debug.sethook(function(event)
  local f=debug.getinfo(2,'f').func
  if f==floor or f==mod then
    if event=='call' then calls=calls+1 elseif event=='return' then returns=returns+1 end
  end
end,'cr')
local observed=floor(7.5)
local remainder=mod(7,4)
debug.sethook()
assert(observed==7 and remainder==3 and calls==2 and returns==2)
return 42
"#,
    );
}

#[test]
fn literal_substitution_batches_match_stepped_substitution() {
    // Literal replacements batch matches until the first buffer flush. A
    // configured budget keeps one native step per match, so both modes must
    // produce identical strings, counts and diagnostics.
    let source = br#"
local out={}
local function add(...)
 local n=select('#',...)
 for i=1,n do out[#out+1]=tostring((select(i,...))) end
 out[#out+1]='|'
end
local long=string.rep('ab-cd ',400)
local subjects={'',' not ID( ( 1 < 2 ) and ID(x) )','hello world',long,long..'tail'}
local cases={
 {'ID',''},{'ID','identity'},{'o','0'},{'%s+','_'},{'(%w+)','<%1>'},
 {'%w+','%0%0'},{'','-'},{'x*','.'},{'^ab','AB'},{'^','>'},{'b',7},
 {'()','%1'},{'(a)(b)','%2%1%%'},{'z','none'},{'[%-]',string.rep('#',600)},
}
for _,subject in ipairs(subjects) do
 for _,case in ipairs(cases) do
  for _,limit in ipairs{false,0,1,3,1000} do
   if limit then add(string.gsub(subject,case[1],case[2],limit))
   else add(string.gsub(subject,case[1],case[2])) end
  end
 end
end
add(pcall(string.gsub,'abc','(b)','%2'))
add(pcall(string.gsub,long,'d','%9'))
add(pcall(string.gsub,'abc','(','x'))
return table.concat(out,',')
"#;
    let program = compile(source).unwrap();
    let mut results = Vec::new();
    for ordinary in [false, true] {
        let mut vm = Vm::new();
        if ordinary {
            vm.set_instruction_limit(Some(u64::MAX));
        }
        let values = vm.execute(&program).unwrap();
        let [Value::String(id)] = values[..] else {
            panic!("substitution digest is a string")
        };
        results.push(vm.string_bytes(id).unwrap().to_vec());
    }
    assert!(results[0].len() > 100_000);
    assert_eq!(results[0], results[1]);
}

#[test]
fn math_fast_results_match_observed_dispatch_bit_for_bit() {
    let program = compile(
        br#"
local functions={math.abs,math.floor,math.ceil,math.sqrt,math.sin,math.cos,
  math.tan,math.exp,math.log,math.log10,math.asin,math.acos,math.atan,
  math.sinh,math.cosh,math.tanh,math.deg,math.rad}
local numbers={-0.0,0.0,-2.5,0.25,2.5,0/0,1/0,-1/0}
local results={}
for _,f in ipairs(functions) do
  for _,x in ipairs(numbers) do
    results[#results+1]=f(x,'ignored extra argument')
  end
end
for _,f in ipairs{math.pow,math.fmod,math.atan2} do
  for _,x in ipairs(numbers) do
    for _,y in ipairs(numbers) do
      results[#results+1]=f(x,y,'ignored extra argument')
    end
  end
end
return unpack(results)
"#,
    )
    .unwrap();
    let mut outputs = Vec::new();
    for observed in [false, true] {
        let mut vm = Vm::new();
        if observed {
            vm.set_instruction_limit(Some(u64::MAX));
        }
        outputs.push(
            vm.execute(&program)
                .unwrap()
                .iter()
                .map(|value| match value {
                    Value::Number(number) => number.to_bits(),
                    other => panic!("math returned non-number: {other:?}"),
                })
                .collect::<Vec<_>>(),
        );
    }
    assert_eq!(outputs[0].len(), 144 + 3 * 8 * 8);
    assert_eq!(outputs[0], outputs[1]);
    assert_eq!(outputs[0][0], 0.0f64.to_bits()); // abs(-0) is +0.
    assert_eq!(outputs[0][4 * 8], (-0.0f64).to_bits()); // sin(-0) is -0.
    assert_eq!(outputs[0][17 * 8], (-0.0f64).to_bits()); // rad(-0) is -0.
}

#[test]
fn math_non_numeric_arguments_and_hooks_keep_native_behavior() {
    check_both(
        br#"
for _,value in ipairs{false,{},'not a number'} do
  assert(not pcall(math.sqrt,value))
end
assert(math.floor('42.9')==42)
assert(math.abs(-42,'ignored')==42)
assert(not pcall(math.sin))
assert(math.pow('2',3)==8 and math.fmod(9,'4')==1)
assert(not pcall(math.pow,2) and not pcall(math.atan2,0,false))
local callable=setmetatable({},{__call=math.abs})
assert(not pcall(callable,-42))
local fn,binary=math.abs,math.fmod
local calls,returns=0,0
debug.sethook(function(event)
  local active=debug.getinfo(2,'f').func
  if active==fn or active==binary then
    if event=='call' then calls=calls+1 end
    if event=='return' then returns=returns+1 end
  end
end,'cr')
local result=fn(-42)
local remainder=binary(-9,4)
debug.sethook()
assert(calls==2 and returns==2 and remainder==-1)
local function tail(x) return math.abs(x) end
assert(result==42)
return tail(-42)
"#,
    );
}

#[test]
fn raw_scalar_builtins_preserve_identity_coercion_and_errors() {
    check_both(
        br#"
local t={[1]=42,[false]=-0.0}
local other=setmetatable({},{__index=function() error('metamethod ran') end})
local nan=0/0
assert(rawequal(0,-0.0) and not rawequal(nan,nan))
assert(rawequal(t,t) and not rawequal(t,other))
assert(rawget(t,1)==42 and rawget(t,2)==nil)
assert(1/rawget(t,false)==-math.huge)
assert(rawget(other,'missing')==nil and rawget(t,nan)==nil)
assert(1/tonumber(-0.0)==-math.huge)
assert(tonumber(nan)~=tonumber(nan))
assert(tonumber('42')==42 and tonumber('ff',16)==255)
assert(1/tonumber(' -0\0ignored')==-math.huge and tonumber('0x1p3')==8)
assert(tonumber('invalid')==nil and tonumber({})==nil and tonumber(nil)==nil)
assert(tonumber('42',nil)==42 and not pcall(tonumber) and not pcall(tonumber,'42',1))
assert(not pcall(rawget,42,1) and not pcall(rawget,t))
assert(not pcall(rawequal,1) and tonumber(false)==nil)
return 42
"#,
    );
}

#[test]
fn raw_scalar_builtins_still_emit_native_call_and_return_hooks() {
    let source = br#"
local functions={rawequal,rawget,tonumber}
local calls={0,0,0};local returns={0,0,0}
debug.sethook(function(event)
  local active=debug.getinfo(2,'f').func
  for i=1,3 do
    if active==functions[i] then
      if event=='call' then calls[i]=calls[i]+1 end
      if event=='return' then returns[i]=returns[i]+1 end
    end
  end
end,'cr')
assert(functions[1](4,4))
assert(functions[2]({42},1)==42)
assert(functions[3]('42')==42)
debug.sethook()
for i=1,3 do assert(calls[i]==1 and returns[i]==1) end
return 42
"#;
    let mut vm = Vm::new();
    assert_eq!(
        vm.execute(&compile(source).unwrap()).unwrap(),
        [Value::Number(42.)]
    );
}

#[test]
fn immediate_scalar_sources_preserve_results_side_effects_and_observers() {
    check_both(
        br#"
collectgarbage('stop')
local value = loadstring('local x=6; x=x*7; return x')()
assert(value==42)
local value = assert(loadstring('local x=6; x=x*7; return x'))()
assert(value==42)
assert(loadstring('local x=6; assert(x==6)'))()
assert(select('#', loadstring('local x=1')())==0)
assert(select('#', assert(loadstring('local x=1; return nil'))())==1)
local missing = assert(loadstring('local x=1'))()
assert(missing==nil)
assert(1/assert(loadstring('local x=-0; return x'))()==-1/0)
local flag = assert(loadstring('local x=3; return x==3'))()
assert(flag==true)
local count = 0
local saved = assert
assert = function(value) count=count+1; return value end
local n = saved(loadstring('local x=6; assert(x==6); return x*7'))()
saved(n==42 and count==1)
assert = saved
local calls = 0
local other = function(f) calls=calls+1; return f end
other(loadstring('local x=7; assert(x==7)'))()
assert(calls==1)
global_counter = 0
assert(loadstring('local x=1; global_counter=global_counter+x'))()
assert(global_counter==1)
local function bad()
  assert(loadstring('local x=1; assert(x==2)'))()
end
local ok,message=pcall(bad)
assert(not ok and string.find(message,'assertion failed',1,true))
local function invalid()
  assert(loadstring('local x=1; @'))()
end
assert(not pcall(invalid))
local effects, environment = 0, getfenv(0)
local env = setmetatable({}, {__index=function(_,name)
  if name=='assert' then effects=effects+1 end
  return environment[name]
end})
setfenv(0,env)
assert(loadstring('local x=1; assert(x==1)'))()
setfenv(0,environment)
assert(effects==1)

local text='local x=7; assert(x==7)'
local entered,returned=0,0
debug.sethook(function(kind)
  if debug.getinfo(2,'S').source==text then
    if kind=='call' then entered=entered+1 elseif kind=='return' then returned=returned+1 end
  end
end,'cr')
assert(loadstring(text))()
debug.sethook()
assert(entered==1 and returned==1)
return 42
"#,
    );
}

#[test]
fn immediate_medium_scalar_source_transactions_preserve_globals_and_observers() {
    check_both(br#"
collectgarbage('collect')
collectgarbage('stop')
local function pad(text) return 'local x=1; '..string.rep(' ',300)..text end
EFFECT_X, EFFECT_Y, EFFECT_Z = 4, true, 1
EFFECT_Z = nil
function EFFECT_ID(a,b) return b end
local local_capture=19
local function read_capture() return local_capture end
-- Direct grammar supports comparisons, branches, fixed globals and calls.
-- This path has no table, arithmetic expression or explicit return.
local s=pad('EFFECT_X=41; EFFECT_X=EFFECT_ID(99,42); EFFECT_Y=false; EFFECT_Z=nil; EFFECT_Z=not EFFECT_Y; assert(EFFECT_X==42)')
assert(loadstring(s))()
assert(EFFECT_X==42 and EFFECT_Y==false and EFFECT_Z==true and read_capture()==19)
-- More constant indices than the bounded direct-mapped environment cache:
-- a staged write must still be read after its entry is evicted.
local cache_body={'EFFECT_X=41'}
for i=1,20 do
  local name='EFFECT_CACHE_'..i
  _G[name]=i
  cache_body[#cache_body+1]='x='..name
end
cache_body[#cache_body+1]='assert(EFFECT_X==41); EFFECT_X=42'
s=pad(table.concat(cache_body,'; '))
assert(loadstring(s))()
assert(EFFECT_X==42)
-- Overflow the ordered write log. The prepared ordinary program must run
-- from its first instruction with the externally visible state untouched.
local write_body={}
for i=1,36 do write_body[i]='EFFECT_X='..i end
s=pad(table.concat(write_body,'; ')..'; EFFECT_X=42')
assert(loadstring(s))()
assert(EFFECT_X==42)
s=pad('EFFECT_X=43; EFFECT_Y=false; assert(EFFECT_Y); EFFECT_X=1')
local ok,err=pcall(function() assert(loadstring(s))() end)
assert(not ok and string.find(err,'assertion failed',1,true) and EFFECT_X==43)
EFFECT_X,EFFECT_Y,EFFECT_Z=4,true,nil
s = pad('EFFECT_X=EFFECT_X+2; EFFECT_Y=false; EFFECT_X=EFFECT_X*7; EFFECT_Z=EFFECT_ID(99,EFFECT_X); return EFFECT_Z')
assert(assert(loadstring(s))()==42 and EFFECT_X==42 and EFFECT_Y==false and EFFECT_Z==42)
assert(read_capture()==19)
s=pad('if EFFECT_Y then EFFECT_X=0 else EFFECT_X=EFFECT_X+1 end; EFFECT_X=nil; EFFECT_X=41; EFFECT_Z=not EFFECT_Y; return EFFECT_X+1')
assert(assert(loadstring(s))()==42 and EFFECT_X==41 and EFFECT_Z==true)
s=pad('while x<7 do x=x+1 end; EFFECT_X=x*6; return EFFECT_X')
assert(assert(loadstring(s))()==42 and EFFECT_X==42)
-- Unknown/mutating Lua calls must get ordinary execution, and staged
-- writes must not be replayed before the real chunk runs.
local observed=0
function EFFECT_F(v)
  observed=observed+1
  assert(EFFECT_X==43)
  return v
end
s=pad('EFFECT_X=43; EFFECT_Y=EFFECT_F(42); EFFECT_X=44')
assert(loadstring(s))()
assert(EFFECT_Y==42 and EFFECT_X==44 and observed==1)
s=pad('EFFECT_X=45; EFFECT_Y={}')
assert(loadstring(s))()
assert(type(EFFECT_Y)=='table' and EFFECT_X==45)
-- A missing slot cannot be inserted by a transaction.
s=pad('EFFECT_X=46; EFFECT_NEW_KEY=42')
assert(loadstring(s))()
assert(EFFECT_NEW_KEY==42 and EFFECT_X==46)
-- Failure preserves ordinary partial effects and the actual error.
s=pad('EFFECT_X=47; assert(false); EFFECT_X=1')
local ok,err=pcall(function() assert(loadstring(s))() end)
assert(not ok and string.find(err,'assertion failed',1,true) and EFFECT_X==47)
local original_assert=assert
assert=function(v) observed=observed+1; return v end
s=pad('EFFECT_X=48; assert(true)')
loadstring(s)()
assert=original_assert
assert(observed==2 and EFFECT_X==48)
-- Hooks must still observe the exact chunk, not the speculative evaluator.
local calls,returns=0,0
s=pad('EFFECT_X=49')
debug.sethook(function(kind)
  if debug.getinfo(2,'S').source==s then
    if kind=='call' then calls=calls+1 elseif kind=='return' then returns=returns+1 end
  end
end,'cr')
assert(loadstring(s))()
debug.sethook()
assert(calls==1 and returns==1 and EFFECT_X==49)
-- Global metatable dispatch cannot be bypassed.
local writes=0
setmetatable(_G,{__newindex=function(t,k,v) writes=writes+1; rawset(t,k,v) end})
s=pad('EFFECT_X=50; EFFECT_META_KEY=42')
assert(loadstring(s))()
assert(EFFECT_META_KEY==42 and writes==1 and EFFECT_X==50)
setmetatable(_G,nil)
return 42
"#);
}
