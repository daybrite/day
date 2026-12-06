// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

#import <Foundation/Foundation.h>
#import <CoreLocation/CoreLocation.h>
#import <Contacts/Contacts.h>
#import <arpa/inet.h>
#import <ifaddrs.h>
#import <net/if.h>

// Passive interface snapshot. Only physical Wi-Fi/Ethernet and cellular interfaces contribute.
// Omit IP evidence when an addressed tunnel is present. Apple also creates idle link-local tunnels.
static void appendAddresses(NSMutableArray<NSString *> *lines) {
    struct ifaddrs *head = NULL;
    if (getifaddrs(&head) != 0) return;
    NSMutableSet<NSString *> *addresses = [NSMutableSet set];
    BOOL tunnel = NO;
    for (struct ifaddrs *i = head; i; i = i->ifa_next) {
        if (!i->ifa_addr || !(i->ifa_flags & IFF_UP) || !(i->ifa_flags & IFF_RUNNING) || (i->ifa_flags & IFF_LOOPBACK)) continue;
        int family = i->ifa_addr->sa_family;
        const void *address;
        if (family == AF_INET6) {
            const struct in6_addr *v6 = &((struct sockaddr_in6 *)i->ifa_addr)->sin6_addr;
            if (IN6_IS_ADDR_LINKLOCAL(v6) || IN6_IS_ADDR_UNSPECIFIED(v6)) continue;
            address = v6;
        } else if (family == AF_INET) {
            address = &((struct sockaddr_in *)i->ifa_addr)->sin_addr;
        } else continue;
        NSString *name = @(i->ifa_name);
        if ([name hasPrefix:@"utun"] || [name hasPrefix:@"ipsec"] || [name hasPrefix:@"ppp"]) tunnel = YES;
        if (![name hasPrefix:@"en"] && ![name hasPrefix:@"pdp_ip"]) continue;
        char buffer[INET6_ADDRSTRLEN];
        if (inet_ntop(family, address, buffer, sizeof(buffer))) [addresses addObject:[@"ip=" stringByAppendingString:@(buffer)]];
    }
    freeifaddrs(head);
    if (!tunnel) [lines addObjectsFromArray:addresses.allObjects];
}

void day_country_signals(void *context, void (*read)(void *, const char *)) {
    @autoreleasepool {
        NSMutableArray *lines = [NSMutableArray arrayWithObject:[@"zone=" stringByAppendingString:NSTimeZone.localTimeZone.name]];
        NSString *country = NSLocale.currentLocale.countryCode;
        if (country) [lines addObject:[@"region=" stringByAppendingString:country]];
        for (NSString *tag in NSLocale.preferredLanguages) [lines addObject:[@"locale=" stringByAppendingString:tag]];
        appendAddresses(lines);
        read(context, [lines componentsJoinedByString:@"\n"].UTF8String);
    }
}

// CLGeocoder is the common Core Location provider down to Day's deployment floor.
// Apple deprecated it in the 26 SDK in favor of MapKit.
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
void day_geocode(int64_t request, const char *address, double lat, double lon,
                 void (*done)(int64_t, int, const char *)) {
    NSString *query = address ? [NSString stringWithUTF8String:address] : nil;
    dispatch_async(dispatch_get_main_queue(), ^{
        __block CLGeocoder *geocoder = [[CLGeocoder alloc] init];
        CLGeocodeCompletionHandler completion = ^(NSArray<CLPlacemark *> *places, NSError *error) {
            geocoder = nil;
            if (error && !([error.domain isEqualToString:kCLErrorDomain] &&
                    (error.code == kCLErrorGeocodeFoundNoResult || (error.code == kCLErrorGeocodeFoundPartialResult && places.count)))) {
                done(request, 2, "");
                return;
            }
            NSMutableArray *results = [NSMutableArray array];
            for (CLPlacemark *p in places) {
                if (!p.location) continue;
                CLLocationCoordinate2D point = p.location.coordinate;
                NSMutableDictionary *item = [@{@"latitude": @(point.latitude), @"longitude": @(point.longitude)} mutableCopy];
                item[@"name"] = p.name;
                if (p.postalAddress) item[@"address"] = [CNPostalAddressFormatter stringFromPostalAddress:p.postalAddress style:CNPostalAddressFormatterStyleMailingAddress];
                item[@"locality"] = p.locality;
                item[@"administrative_area"] = p.administrativeArea;
                item[@"country"] = p.country;
                item[@"country_code"] = p.ISOcountryCode;
                [results addObject:item];
            }
            NSData *data = [NSJSONSerialization dataWithJSONObject:results options:0 error:NULL];
            NSString *json = [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
            done(request, json ? 0 : 2, json.UTF8String ?: "");
        };
        if (query) [geocoder geocodeAddressString:query completionHandler:completion];
        else [geocoder reverseGeocodeLocation:[[CLLocation alloc] initWithLatitude:lat longitude:lon] completionHandler:completion];
    });
}
#pragma clang diagnostic pop
