// Linux integration fixture. Run only on a private dbus-run-session bus.
// This test process implements org.bluez without access to any real adapter.
#include <assert.h>
#include <stdio.h>
#include <string.h>
#include <systemd/sd-bus.h>

#define AD "/org/bluez/hci0"
#define DEV AD "/dev_11_22_33_44_55_66"
#define SVC DEV "/service0001"
#define CH SVC "/char0002"
#define SERVICE "0000180d-0000-1000-8000-00805f9b34fb"
#define VALUE "00002a37-0000-1000-8000-00805f9b34fb"
#define GATT "org.bluez.GattCharacteristic1"
static int connected, scanning, notify;
static int property(sd_bus *bus, const char *path, const char *iface, const char *key,
                    sd_bus_message *reply, void *ctx, sd_bus_error *error) {
    if (!strcmp(key, "Address")) return sd_bus_message_append(reply, "s", "11:22:33:44:55:66");
    if (!strcmp(key, "AddressType")) return sd_bus_message_append(reply, "s", "public");
    if (!strcmp(key, "Modalias")) return sd_bus_message_append(reply, "s", "usb:v1234p5678d90AB");
    if (!strcmp(key, "Name")) return sd_bus_message_append(reply, "s", "Advertisement");
    if (!strcmp(key, "Alias")) return sd_bus_message_append(reply, "s", connected ? " GAP " : " Sensor ");
    if (!strcmp(key, "UUIDs")) return sd_bus_message_append(reply, "as", 1, SERVICE);
    if (!strcmp(key, "UUID")) return sd_bus_message_append(reply, "s", !strcmp(path, CH) ? VALUE : SERVICE);
    if (!strcmp(key, "Flags")) return sd_bus_message_append(reply, "as", 1, "notify");
    if (!strcmp(key, "Value")) return sd_bus_message_append(reply, "ay", 3, 1, 0x23, 1);
    int value = !strcmp(key, "Primary") || !strcmp(key, "Powered");
    if (!strcmp(key, "Connected") || !strcmp(key, "ServicesResolved")) value = connected;
    if (!strcmp(key, "Discovering")) value = scanning;
    return sd_bus_message_append(reply, "b", value);
}
static int power(sd_bus *bus, const char *path, const char *iface, const char *key,
                 sd_bus_message *value, void *ctx, sd_bus_error *error) {
    int enabled;
    assert(sd_bus_message_read(value, "b", &enabled) > 0 && enabled);
    fprintf(stderr, "Powered\n");
    return 1;
}
static int method(sd_bus_message *m, void *ctx, sd_bus_error *error) {
    const char *key = sd_bus_message_get_member(m);
    if (!strcmp(key, "StartDiscovery")) scanning = 1;
    if (!strcmp(key, "StopDiscovery")) scanning = 0;
    if (!strcmp(key, "Connect")) { assert(!scanning); connected = 1; }
    if (!strcmp(key, "Disconnect")) connected = notify = 0;
    if (!strcmp(key, "StartNotify")) { assert(connected); notify = 1; }
    if (!strcmp(key, "StopNotify")) notify = 0;
    fprintf(stderr, "%s\n", key);
    return sd_bus_reply_method_return(m, "");
}
#define P(n,t) SD_BUS_PROPERTY(n,t,property,0,SD_BUS_VTABLE_PROPERTY_EMITS_CHANGE)
#define M(n,t) SD_BUS_METHOD(n,t,"",method,SD_BUS_VTABLE_UNPRIVILEGED)
#define COMMON P("Address","s"),P("AddressType","s"),P("Name","s"),P("Alias","s")
static const sd_bus_vtable adapter[] = {
    SD_BUS_VTABLE_START(0),COMMON,P("Modalias","s"),SD_BUS_WRITABLE_PROPERTY("Powered","b",property,power,0,0),P("Discovering","b"),
    M("SetDiscoveryFilter","a{sv}"),M("StartDiscovery",""),M("StopDiscovery",""),SD_BUS_VTABLE_END
};
static const sd_bus_vtable device[] = {
    SD_BUS_VTABLE_START(0),COMMON,P("UUIDs","as"),P("Connected","b"),P("Paired","b"),
    P("Trusted","b"),P("Blocked","b"),P("LegacyPairing","b"),P("ServicesResolved","b"),
    M("Connect",""),M("Disconnect",""),SD_BUS_VTABLE_END
};
static const sd_bus_vtable service[] = {
    SD_BUS_VTABLE_START(0),P("UUID","s"),P("Primary","b"),SD_BUS_VTABLE_END
};
static const sd_bus_vtable characteristic[] = {
    SD_BUS_VTABLE_START(0),P("UUID","s"),P("Flags","as"),P("Value","ay"),
    M("StartNotify",""),M("StopNotify",""),SD_BUS_VTABLE_END
};
int main(void) {
    sd_bus *bus;
    assert(sd_bus_open_user(&bus) >= 0);
    assert(sd_bus_add_object_manager(bus,NULL,"/") >= 0);
    assert(sd_bus_add_object_vtable(bus,NULL,AD,"org.bluez.Adapter1",adapter,NULL)>=0);
    assert(sd_bus_add_object_vtable(bus,NULL,DEV,"org.bluez.Device1",device,NULL)>=0);
    assert(sd_bus_add_object_vtable(bus,NULL,SVC,"org.bluez.GattService1",service,NULL)>=0);
    assert(sd_bus_add_object_vtable(bus,NULL,CH,GATT,characteristic,NULL)>=0);
    assert(sd_bus_request_name(bus,"org.bluez",0)>=0);
    puts("ready");
    fflush(stdout);
    for (;;) {
        int result = sd_bus_process(bus,NULL);
        if (result < 0) return 1;
        if (result) continue;
        if (notify) sd_bus_emit_properties_changed(bus,CH,GATT,"Value",NULL);
        if (sd_bus_wait(bus,50000)<0) return 1;
    }
}
