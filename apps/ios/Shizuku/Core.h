#pragma once
typedef struct ShizukuStore ShizukuStore;
ShizukuStore *shizuku_open(const char *path);
/// Slow; any thread.
char *shizuku_shield_rules(void);
char *shizuku_call(ShizukuStore *store, const char *request);
void shizuku_free(char *text);
