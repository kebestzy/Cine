/*
 * Native bootstrap for the Rust bundle. Build with UCRT64 gcc, as C.
 * All runtime paths follow Cine.exe; no Python or GI environment is needed.
 * Pixbuf's absolute-path cache is generated per launch in a writable user dir.
 * SPDX-License-Identifier: GPL-3.0-or-later
 */
#define WIN32_LEAN_AND_MEAN
#ifndef UNICODE
#define UNICODE
#endif
#ifndef _UNICODE
#define _UNICODE
#endif
#include <windows.h>
#include <shellapi.h>
#include <shlobj.h>
#include <stdio.h>
#include <stdlib.h>
#include <wchar.h>

#define PATH_CHARS 32768
static wchar_t app_dir[PATH_CHARS];
static wchar_t log_path[PATH_CHARS];

static void log_line(const wchar_t *message)
{
    FILE *file = _wfopen(log_path, L"a, ccs=UTF-8");
    if (file) {
        SYSTEMTIME now;
        GetLocalTime(&now);
        fwprintf(file, L"%04u-%02u-%02u %02u:%02u:%02u %ls\n",
                 now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute,
                 now.wSecond, message);
        fclose(file);
    }
}

static void fatal(const wchar_t *message)
{
    log_line(message);
    /* A CI startup failure must exit instead of waiting for a dialog. */
    if (!GetEnvironmentVariableW(L"CINE_SMOKE_TEST", NULL, 0))
        MessageBoxW(NULL, message, L"Cine startup failed", MB_OK | MB_ICONERROR);
}

static int join(wchar_t *out, const wchar_t *base, const wchar_t *relative)
{
    int count = _snwprintf(out, PATH_CHARS, L"%ls\\%ls", base, relative);
    if (count < 0 || count >= PATH_CHARS) {
        fatal(L"Runtime path exceeds the Windows path limit.");
        return 0;
    }
    return 1;
}

static int set_env(const wchar_t *name, const wchar_t *value)
{
    if (SetEnvironmentVariableW(name, value)) return 1;
    log_line(name);
    fatal(L"Failed to prepare the runtime environment.");
    return 0;
}

static int set_relative_env(const wchar_t *name, const wchar_t *relative)
{
    wchar_t path[PATH_CHARS];
    return join(path, app_dir, relative) && set_env(name, path);
}

static int file_exists(const wchar_t *path)
{
    DWORD attrs = GetFileAttributesW(path);
    return attrs != INVALID_FILE_ATTRIBUTES && !(attrs & FILE_ATTRIBUTE_DIRECTORY);
}

static int make_dir(const wchar_t *path)
{
    DWORD attrs;
    if (CreateDirectoryW(path, NULL)) return 1;
    attrs = GetFileAttributesW(path);
    return attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY);
}

/* Quote using the Windows CRT backslash/quote rules, including trailing '\\'. */
static int put_char(wchar_t **cursor, size_t *remaining, wchar_t value)
{
    if (*remaining <= 1) return 0;
    *(*cursor)++ = value;
    --*remaining;
    **cursor = L'\0';
    return 1;
}

static int quote_arg(wchar_t **cursor, size_t *remaining, const wchar_t *arg)
{
    const wchar_t *p = arg;
    if (!put_char(cursor, remaining, L'"')) return 0;
    for (;;) {
        size_t slashes = 0;
        size_t count;
        while (*p == L'\\') { ++slashes; ++p; }
        count = (*p == L'"' || !*p) ? slashes * 2 : slashes;
        while (count--) if (!put_char(cursor, remaining, L'\\')) return 0;
        if (!*p) break;
        if (*p == L'"' && !put_char(cursor, remaining, L'\\')) return 0;
        if (!put_char(cursor, remaining, *p++)) return 0;
    }
    return put_char(cursor, remaining, L'"');
}

static wchar_t *command_line(const wchar_t *exe, int argc, wchar_t **argv)
{
    wchar_t *line = calloc(PATH_CHARS, sizeof(wchar_t));
    wchar_t *cursor = line;
    size_t remaining = PATH_CHARS;
    int i;
    if (!line) return NULL;
    if (!quote_arg(&cursor, &remaining, exe)) goto too_long;
    for (i = 1; i < argc; ++i) {
        if (!put_char(&cursor, &remaining, L' ') ||
            !quote_arg(&cursor, &remaining, argv[i])) goto too_long;
    }
    return line;
too_long:
    free(line);
    fatal(L"Command line exceeds the Windows command line limit.");
    return NULL;
}

static int prepend_bin(const wchar_t *bin)
{
    DWORD length = GetEnvironmentVariableW(L"PATH", NULL, 0);
    size_t size = wcslen(bin) + (size_t)length + 2;
    wchar_t *path = calloc(size, sizeof(wchar_t));
    size_t offset;
    int result;
    if (!path) return 0;
    wcscpy(path, bin);
    offset = wcslen(path);
    if (length) {
        path[offset++] = L';';
        if (!GetEnvironmentVariableW(L"PATH", path + offset, length)) {
            free(path);
            return 0;
        }
    }
    result = set_env(L"PATH", path);
    free(path);
    return result;
}

/* stdout/stderr handles are inherited only by the intended child. The launcher
 * itself has no console. The app's diagnostics remain available in cine.log. */
static int start_process(const wchar_t *exe, wchar_t *line, HANDLE output,
                         HANDLE errors, PROCESS_INFORMATION *process)
{
    SECURITY_ATTRIBUTES security = {sizeof(SECURITY_ATTRIBUTES), NULL, TRUE};
    STARTUPINFOW startup;
    HANDLE input = CreateFileW(L"NUL", GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE,
                               &security, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, NULL);
    BOOL ok;
    if (input == INVALID_HANDLE_VALUE) return 0;
    ZeroMemory(&startup, sizeof(startup));
    ZeroMemory(process, sizeof(*process));
    startup.cb = sizeof(startup);
    startup.dwFlags = STARTF_USESTDHANDLES;
    startup.hStdInput = input;
    startup.hStdOutput = output;
    startup.hStdError = errors;
    ok = CreateProcessW(exe, line, NULL, NULL, TRUE, CREATE_NO_WINDOW,
                        NULL, NULL, &startup, process);
    CloseHandle(input);
    if (!ok) {
        wchar_t message[128];
        _snwprintf(message, 128, L"CreateProcessW failed with error %lu", GetLastError());
        log_line(message);
    }
    return ok != FALSE;
}

static int pixbuf_cache(const wchar_t *cache_dir, HANDLE errors, wchar_t *cache)
{
    wchar_t query[PATH_CHARS];
    wchar_t *line;
    SECURITY_ATTRIBUTES security = {sizeof(SECURITY_ATTRIBUTES), NULL, TRUE};
    PROCESS_INFORMATION process;
    HANDLE output;
    DWORD code = 1;
    int ok;
    if (!join(query, app_dir, L"bin\\gdk-pixbuf-query-loaders.exe")) return 0;
    if (!GetTempFileNameW(cache_dir, L"pix", 0, cache)) return 0;
    output = CreateFileW(cache, GENERIC_WRITE, FILE_SHARE_READ, &security,
                         CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    if (output == INVALID_HANDLE_VALUE) return 0;
    line = command_line(query, 0, NULL);
    ok = line && start_process(query, line, output, errors, &process);
    free(line);
    if (ok) {
        CloseHandle(process.hThread);
        if (WaitForSingleObject(process.hProcess, 30000) != WAIT_OBJECT_0) {
            TerminateProcess(process.hProcess, 1);
            WaitForSingleObject(process.hProcess, 5000);
        } else {
            GetExitCodeProcess(process.hProcess, &code);
        }
        CloseHandle(process.hProcess);
    }
    CloseHandle(output);
    return ok && code == 0 && set_env(L"GDK_PIXBUF_MODULE_FILE", cache);
}

int WINAPI wWinMain(HINSTANCE instance, HINSTANCE previous, PWSTR tail, int show)
{
    wchar_t user_dir[PATH_CHARS], cache_dir[PATH_CHARS], app_log[PATH_CHARS];
    wchar_t exe[PATH_CHARS], bin[PATH_CHARS], cache[PATH_CHARS] = {0};
    wchar_t *slash, *line = NULL;
    wchar_t **argv = NULL;
    SECURITY_ATTRIBUTES security = {sizeof(SECURITY_ATTRIBUTES), NULL, TRUE};
    HANDLE errors = INVALID_HANDLE_VALUE;
    PROCESS_INFORMATION process;
    DWORD length, code = 1;
    int argc = 0;
    (void)instance; (void)previous; (void)tail; (void)show;

    length = GetModuleFileNameW(NULL, app_dir, PATH_CHARS);
    if (!length || length >= PATH_CHARS) return 1;
    slash = wcsrchr(app_dir, L'\\');
    if (!slash) return 1;
    *slash = L'\0';
    if (FAILED(SHGetFolderPathW(NULL, CSIDL_LOCAL_APPDATA, NULL,
                              SHGFP_TYPE_CURRENT, user_dir))) return 1;
    if (!join(cache_dir, user_dir, L"Cine") || !make_dir(cache_dir)) return 1;
    wcscpy(user_dir, cache_dir);
    if (!join(log_path, user_dir, L"cine-launcher.log") ||
        !join(app_log, user_dir, L"cine.log") ||
        !join(cache_dir, user_dir, L"cache") || !make_dir(cache_dir)) return 1;
    log_line(L"Starting Rust bundle");
    log_line(app_dir);

    if (!join(bin, app_dir, L"bin") ||
        !join(exe, app_dir, L"bin\\cine-rs.exe")) goto done;
    if (!file_exists(exe)) {
        fatal(L"bin\\cine-rs.exe is missing. Please reinstall Cine.");
        goto done;
    }
    if (!prepend_bin(bin) ||
        !set_env(L"CINE_BUNDLE_DIR", app_dir) ||
        !set_relative_env(L"CINE_DATA_DIR", L"share") ||
        !set_relative_env(L"CINE_LOCALE_DIR", L"share\\locale") ||
        !set_relative_env(L"XDG_DATA_DIRS", L"share") ||
        !set_relative_env(L"GTK_DATA_PREFIX", L"") ||
        !set_relative_env(L"GTK_EXE_PREFIX", L"") ||
        !set_relative_env(L"GTK_PATH", L"lib\\gtk-4.0") ||
        !set_relative_env(L"GSETTINGS_SCHEMA_DIR", L"share\\glib-2.0\\schemas") ||
        !set_relative_env(L"GIO_MODULE_DIR", L"lib\\gio\\modules") ||
        !set_env(L"GIO_EXTRA_MODULES", NULL) ||
        !set_relative_env(L"GDK_PIXBUF_MODULEDIR", L"lib\\gdk-pixbuf-2.0\\2.10.0\\loaders") ||
        !set_relative_env(L"FONTCONFIG_FILE", L"etc\\fonts\\fonts.conf") ||
        !set_relative_env(L"FONTCONFIG_PATH", L"etc\\fonts")) goto done;
    if (!GetEnvironmentVariableW(L"GSK_RENDERER", NULL, 0) &&
        !set_env(L"GSK_RENDERER", L"gl")) goto done;

    errors = CreateFileW(app_log, FILE_APPEND_DATA, FILE_SHARE_READ | FILE_SHARE_WRITE,
                         &security, OPEN_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    if (errors == INVALID_HANDLE_VALUE) {
        fatal(L"Could not open the startup log in LocalAppData\\Cine.");
        goto done;
    }
    if (!pixbuf_cache(cache_dir, errors, cache)) {
        fatal(L"Could not generate the relocated image loader cache. See LocalAppData\\Cine\\cine.log.");
        goto done;
    }
    argv = CommandLineToArgvW(GetCommandLineW(), &argc);
    if (!argv) goto done;
    line = command_line(exe, argc, argv);
    if (!line) goto done;
    /* Keep the caller's working directory so relative media arguments survive. */
    if (!start_process(exe, line, errors, errors, &process)) {
        fatal(L"Failed to start Cine. See LocalAppData\\Cine\\cine-launcher.log.");
        goto done;
    }
    CloseHandle(process.hThread);
    if (WaitForSingleObject(process.hProcess, INFINITE) == WAIT_OBJECT_0)
        GetExitCodeProcess(process.hProcess, &code);
    CloseHandle(process.hProcess);
    {
        wchar_t message[128];
        _snwprintf(message, 128, L"Rust application exited with code %lu", code);
        log_line(message);
    }
done:
    free(line);
    if (argv) LocalFree(argv);
    if (errors != INVALID_HANDLE_VALUE) CloseHandle(errors);
    if (*cache) DeleteFileW(cache);
    return (int)code;
}
