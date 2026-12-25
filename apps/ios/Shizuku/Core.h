#pragma once
typedef struct ShizukuStore ShizukuStore;
ShizukuStore *shizuku_open(const char *path);
char *shizuku_call(ShizukuStore *store, const char *request);
void shizuku_free(char *text);
