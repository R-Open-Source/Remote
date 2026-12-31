#pragma once
#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif
// One client per process. Strings use UTF-8. The caller owns strings returned
// by remote_poll and remote_export_login, and must release with remote_free.
void remote_start(const char *platform); // "macOS", "Windows", "Android", "iOS"
// Pass a dedicated, app-private directory. Never accept a path from the UI.
void remote_start_at(const char *platform, const char *directory);
void remote_command(const char *json);
char *remote_poll(void); // null or one JSON object
void remote_free(char *value);
// Only a native mobile host can submit a captured JPEG. Desktop uses native Rust.
void remote_frame(const unsigned char *jpeg, size_t length);
// iOS only. Never expose these tokens to the webview. Only transfer via app group.
char *remote_export_login(void);
void remote_import_login(const char *json);
#ifdef __cplusplus
}
#endif
