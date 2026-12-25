/* SPDX-License-Identifier: Apache-2.0 */
#pragma once
/*
 * The few names of Foundation that libdispatch's classes use to describe themselves. It looks the
 * class up by name when it runs and does without when there is none, so nothing is linked.
 */
#include <objc/NSObject.h>
#include <stdarg.h>

#ifndef NS_RETURNS_INNER_POINTER
#define NS_RETURNS_INNER_POINTER __attribute__((objc_returns_inner_pointer))
#endif

typedef struct _NSZone NSZone;
typedef NSUInteger NSStringEncoding;
typedef NSUInteger NSStringEncodingConversionOptions;

enum {
	NSUTF8StringEncoding = 4,
};

typedef struct _NSRange {
	NSUInteger location;
	NSUInteger length;
} NSRange;

static inline NSRange NSMakeRange(NSUInteger location, NSUInteger length)
{
	return (NSRange){location, length};
}

__attribute__((objc_root_class))
@interface NSString
+ (instancetype)stringWithUTF8String:(const char *)text;
+ (instancetype)stringWithFormat:(NSString *)format, ...;
- (NSUInteger)length;
- (BOOL)getBytes:(void *)buffer
         maxLength:(NSUInteger)size
        usedLength:(NSUInteger *)used
          encoding:(NSStringEncoding)encoding
           options:(NSStringEncodingConversionOptions)options
             range:(NSRange)range
    remainingRange:(NSRange *)left;
@end
