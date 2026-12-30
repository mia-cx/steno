// Prints how hot the chip is, in degrees, and how worried macOS is about it (0 is fine, 3 is critical). Needs no admin
// rights. Apple doesn't document the sensors: clang -fobjc-arc -framework Foundation -framework IOKit heat.m -o heat
#import <Foundation/Foundation.h>

typedef struct __IOHIDEventSystemClient *Client;
extern Client IOHIDEventSystemClientCreate(CFAllocatorRef);
extern void IOHIDEventSystemClientSetMatching(Client, CFDictionaryRef);
extern CFArrayRef IOHIDEventSystemClientCopyServices(Client);
extern CFTypeRef IOHIDServiceClientCopyEvent(CFTypeRef, int64_t, int32_t, int64_t);
extern CFTypeRef IOHIDServiceClientCopyProperty(CFTypeRef, CFStringRef);
extern double IOHIDEventGetFloatValue(CFTypeRef, int32_t);

int main(void) {
    @autoreleasepool {
        const int temperature = 15;
        Client client = IOHIDEventSystemClientCreate(kCFAllocatorDefault);
        IOHIDEventSystemClientSetMatching(client, (__bridge CFDictionaryRef) @{@"PrimaryUsagePage": @0xff00, @"PrimaryUsage": @5});
        double sum = 0, most = 0;
        int count = 0;
        for (id service in CFBridgingRelease(IOHIDEventSystemClientCopyServices(client))) {
            NSString *name = CFBridgingRelease(IOHIDServiceClientCopyProperty((__bridge CFTypeRef)service, CFSTR("Product")));
            CFTypeRef event = IOHIDServiceClientCopyEvent((__bridge CFTypeRef)service, temperature, 0, 0);
            if (!event) continue;
            double value = IOHIDEventGetFloatValue(event, temperature << 16);
            CFRelease(event);
            if (![name containsString:@"tdie"] || value <= 0) continue;
            sum += value, count++, most = MAX(most, value);
        }
        printf("%.0f %.0f %ld\n", count ? sum / count : 0, most, (long)NSProcessInfo.processInfo.thermalState);
    }
}
