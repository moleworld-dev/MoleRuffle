#import <Foundation/Foundation.h>
#import <Security/Security.h>

// 只保管本应用的一个官服账号。条件固定，读取、覆盖与移除都不触及其他域名和服务。
static NSDictionary *moleQuery(void) {
    return @{(__bridge id)kSecClass:(__bridge id)kSecClassInternetPassword,
             (__bridge id)kSecAttrServer:@"mole.61.com",
             (__bridge id)kSecAttrSecurityDomain:@"com.moleworld.moleruffle.official.v1",
             (__bridge id)kSecAttrSynchronizable:@NO};
}

static bool moleStore(NSString *user, NSString *password) {
    if (!user.length || !password.length) return false;
    NSDictionary *attributes = @{(__bridge id)kSecAttrAccount:user,
        (__bridge id)kSecValueData:[password dataUsingEncoding:NSUTF8StringEncoding],
        (__bridge id)kSecAttrAccessible:(__bridge id)kSecAttrAccessibleWhenUnlockedThisDeviceOnly};
    NSDictionary *query = moleQuery();
    OSStatus status = SecItemUpdate((__bridge CFDictionaryRef)query, (__bridge CFDictionaryRef)attributes);
    if (status == errSecItemNotFound) {
        NSMutableDictionary *add = query.mutableCopy;
        [add addEntriesFromDictionary:attributes];
        status = SecItemAdd((__bridge CFDictionaryRef)add, NULL);
    }
    return status == errSecSuccess;
}

static NSDictionary *moleLoad(void) {
    NSMutableDictionary *query = moleQuery().mutableCopy;
    query[(__bridge id)kSecMatchLimit] = (__bridge id)kSecMatchLimitOne;
    query[(__bridge id)kSecReturnAttributes] = @YES;
    query[(__bridge id)kSecReturnData] = @YES;
    CFTypeRef item = NULL;
    if (SecItemCopyMatching((__bridge CFDictionaryRef)query, &item) != errSecSuccess) return nil;
    return CFBridgingRelease(item);
}

bool mole_has_saved(void) {
    return SecItemCopyMatching((__bridge CFDictionaryRef)moleQuery(), NULL) == errSecSuccess;
}

// 这里只保存偏好。账号和密码只通过上面的钥匙串条目读写。
static NSString *const quickPreference = @"official.prefillNativeForm";
bool mole_prefill_enabled(void) {
    return [NSUserDefaults.standardUserDefaults boolForKey:quickPreference];
}
void mole_set_prefill(bool enabled) {
    [NSUserDefaults.standardUserDefaults setBool:enabled forKey:quickPreference];
}

bool mole_forget_saved(void) {
    OSStatus status = SecItemDelete((__bridge CFDictionaryRef)moleQuery());
    if (status != errSecSuccess && status != errSecItemNotFound) return false;
    mole_set_prefill(false);
    return true;
}
