// Draws text at the largest size of an iPhone. Catalyst knows those sizes, but always uses the normal one.
#include <CoreText/CoreText.h>

extern CFStringRef kCTFontContentSizeCategoryAccessibilityXXXL;
extern CTFontDescriptorRef CTFontDescriptorCreateWithTextStyleAndAttributes(CFStringRef, CFStringRef, CFDictionaryRef);
extern CGFloat CTFontDescriptorGetTextStyleSize(CFStringRef, CFStringRef, int, CGFloat *, CGFloat *);

enum { PHONE = 0 };

static CGFloat size(CFStringRef style, CFStringRef category, int platform, CGFloat *weight, CGFloat *line) {
    return CTFontDescriptorGetTextStyleSize(style, kCTFontContentSizeCategoryAccessibilityXXXL, PHONE, weight, line);
}

static CTFontDescriptorRef create(CFStringRef style, CFStringRef category, CFDictionaryRef attributes) {
    CTFontDescriptorRef normal = CTFontDescriptorCreateWithTextStyleAndAttributes(style, category, attributes);
    CGFloat points = size(style, category, PHONE, NULL, NULL);
    CFNumberRef number = CFNumberCreate(NULL, kCFNumberCGFloatType, &points);
    CFDictionaryRef larger = CFDictionaryCreate(NULL, (const void *[]){kCTFontSizeAttribute}, (const void *[]){number}, 1,
        &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
    CTFontDescriptorRef result = CTFontDescriptorCreateCopyWithAttributes(normal, larger);
    CFRelease(larger), CFRelease(number), CFRelease(normal);
    return result;
}

__attribute__((used, section("__DATA,__interpose"))) static struct { const void *ours, *theirs; } hooks[] = {
    {size, CTFontDescriptorGetTextStyleSize},
    {create, CTFontDescriptorCreateWithTextStyleAndAttributes},
};
