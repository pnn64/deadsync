/* LuaJIT and PUC Lua 5.1 companion to examples/official_suite.rs. Linux x86 and x86-64. */
#define _GNU_SOURCE
#include <inttypes.h>
#include <linux/perf_event.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>

#include "lauxlib.h"
#include "lua.h"
#ifndef DEADLUA_PUC_REFERENCE
#include "luajit.h"
#define REFERENCE_EXECUTABLE "official_luajit"
#define REFERENCE_STATE "LuaJIT"
#else
#define REFERENCE_EXECUTABLE "official_puc_lua"
#define REFERENCE_STATE "PUC Lua"
#endif
#include "lualib.h"

struct allocator_counts {
    lua_Alloc allocate;
    void *userdata;
    uint64_t fresh;
    uint64_t resized;
    uint64_t growth;
};

static void *count_request(void *userdata, void *pointer, size_t old_size,
                           size_t size) {
    struct allocator_counts *counts = userdata;
    bool fresh = pointer == NULL;
    void *result = counts->allocate(counts->userdata, pointer, old_size, size);
    if (size != 0 && result != NULL) {
        if (fresh) {
            ++counts->fresh;
            counts->growth += size;
        } else {
            ++counts->resized;
            if (size > old_size)
                counts->growth += size - old_size;
        }
    }
    return result;
}

static int open_cycles(void) {
    struct perf_event_attr event = {
        .type = PERF_TYPE_HARDWARE,
        .size = PERF_ATTR_SIZE_VER0,
        .config = PERF_COUNT_HW_CPU_CYCLES,
        .exclude_kernel = 1,
        .exclude_hv = 1,
    };
    return (int)syscall(SYS_perf_event_open, &event, 0, -1, -1, PERF_FLAG_FD_CLOEXEC);
}

static bool read_cycles(int fd, uint64_t *value) {
    return fd >= 0 && read(fd, value, sizeof(*value)) == sizeof(*value);
}

static uint64_t nanoseconds(void) {
    struct timespec time;
    if (clock_gettime(CLOCK_MONOTONIC, &time) != 0) {
        perror("clock_gettime");
        exit(EXIT_FAILURE);
    }
    return (uint64_t)time.tv_sec * UINT64_C(1000000000) + (uint64_t)time.tv_nsec;
}

static bool check(lua_State *vm, int status) {
    if (status == 0)
        return true;
    const char *error = lua_tostring(vm, -1);
    fprintf(stderr, "%s\n", error ? error : "non-string Lua error");
    return false;
}

int main(int argc, char **argv) {
    if (argc != 3 || (strcmp(argv[1], "cycles") && strcmp(argv[1], "allocations"))) {
        fprintf(stderr, "usage: " REFERENCE_EXECUTABLE " cycles|allocations file.lua\n");
        return EXIT_FAILURE;
    }
    const char *file = argv[2];
    if (strlen(file) >= 64 ||
        strspn(file, "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_.") != strlen(file)) {
        fprintf(stderr, "invalid fixture name\n");
        return EXIT_FAILURE;
    }
    bool allocations = strcmp(argv[1], "allocations") == 0;
    lua_State *vm = luaL_newstate();
    if (vm == NULL) {
        fprintf(stderr, "cannot create " REFERENCE_STATE " state\n");
        return EXIT_FAILURE;
    }
    luaL_openlibs(vm);
#ifndef DEADLUA_PUC_REFERENCE
    if (!luaJIT_setmode(vm, 0, LUAJIT_MODE_ENGINE | LUAJIT_MODE_ON)) {
        fprintf(stderr, "LuaJIT was built without JIT support\n");
        lua_close(vm);
        return EXIT_FAILURE;
    }
#endif
    /* Restore Lua 5.1 aliases used by the fixtures when LuaJIT omits them. */
    const char *bootstrap =
        "_U=true; T=nil; function Message(s) print(s) end; "
        "math.randomseed(0); assert(os.setlocale('C')); "
        "if math.mod == nil then math.mod=math.fmod end; "
        "if string.gfind == nil then string.gfind=string.gmatch end";
    char file_driver[90];
    const char *driver;
    if (strcmp(file, "big.lua") == 0) {
        /* Match the overflow fixture's coroutine driver in all.lua. */
        driver = "local f = coroutine.wrap(assert(loadfile('big.lua'))); "
                 "assert(f() == 'b'); assert(f() == 'a')";
    } else {
        snprintf(file_driver, sizeof(file_driver), "return dofile('%s')", file);
        driver = file_driver;
    }
    if (!check(vm, luaL_loadstring(vm, bootstrap)) || !check(vm, lua_pcall(vm, 0, 0, 0)) ||
        !check(vm, luaL_loadbuffer(vm, driver, strlen(driver), "=official benchmark"))) {
        lua_close(vm);
        return EXIT_FAILURE;
    }

    struct allocator_counts counts = {0};
    uint64_t start_cycles, end_cycles, elapsed = 0;
    bool have_cycles = false;
    int status;
    if (allocations) {
        counts.allocate = lua_getallocf(vm, &counts.userdata);
        lua_setallocf(vm, count_request, &counts);
        status = lua_pcall(vm, 0, 1, 0);
        lua_setallocf(vm, counts.allocate, counts.userdata);
    } else {
        int fd = open_cycles();
        bool have_start_cycles = read_cycles(fd, &start_cycles);
        uint64_t started = nanoseconds();
        status = lua_pcall(vm, 0, 1, 0);
        elapsed = nanoseconds() - started;
        have_cycles = have_start_cycles && read_cycles(fd, &end_cycles);
        if (fd >= 0)
            close(fd);
    }
    if (!check(vm, status)) {
        lua_close(vm);
        return EXIT_FAILURE;
    }

    fprintf(stderr, "BENCH\t%s\t", file);
    if (allocations) {
        fprintf(stderr, "unavailable\tunavailable\t");
    } else {
        fprintf(stderr, "%" PRIu64 "\t", elapsed);
        if (have_cycles)
            fprintf(stderr, "%" PRIu64 "\t", end_cycles - start_cycles);
        else
            fprintf(stderr, "unavailable\t");
    }
    if (lua_type(vm, -1) == LUA_TNUMBER) {
        double number = lua_tonumber(vm, -1);
        uint64_t bits;
        memcpy(&bits, &number, sizeof(bits));
        fprintf(stderr, "%016" PRIx64 "\n", bits);
    } else {
        fprintf(stderr, "none\n");
    }
    if (allocations)
        fprintf(stderr, "ALLOC\t%" PRIu64 "\t%" PRIu64 "\t%" PRIu64 "\n",
                counts.fresh, counts.resized, counts.growth);
    lua_close(vm);
    return EXIT_SUCCESS;
}
