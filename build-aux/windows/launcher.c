/*
 * launcher.c - Cine Windows launcher
 *
 * Sets up the portable runtime environment (bundled Python + GTK + libmpv),
 * then starts cine_win.py with pythonw.exe so no console window is shown.
 * Every path is resolved relative to this executable, so the folder can be
 * moved or installed anywhere.
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <wchar.h>

#define MAX_PATH_LONG 32768

static wchar_t g_app_dir[MAX_PATH_LONG];

static void log_line(const wchar_t *msg)
{
    wchar_t log_path[MAX_PATH_LONG];
    _snwprintf(log_path, MAX_PATH_LONG, L"%ls\\cine-launcher.log", g_app_dir);

    FILE *f = _wfopen(log_path, L"a, ccs=UTF-8");
    if (f) {
        fwprintf(f, L"%ls\n", msg);
        fclose(f);
    }
}

static void join(wchar_t *out, const wchar_t *base, const wchar_t *rel)
{
    _snwprintf(out, MAX_PATH_LONG, L"%ls\\%ls", base, rel);
}

static void set_env(const wchar_t *name, const wchar_t *value)
{
    if (!SetEnvironmentVariableW(name, value)) {
        wchar_t msg[MAX_PATH_LONG];
        _snwprintf(msg, MAX_PATH_LONG, L"failed to set %ls", name);
        log_line(msg);
    }
}

static int file_exists(const wchar_t *path)
{
    DWORD attrs = GetFileAttributesW(path);
    return attrs != INVALID_FILE_ATTRIBUTES && !(attrs & FILE_ATTRIBUTE_DIRECTORY);
}

static void prepend_path(const wchar_t *dir)
{
    wchar_t old[MAX_PATH_LONG] = {0};
    wchar_t combined[MAX_PATH_LONG * 2];

    DWORD n = GetEnvironmentVariableW(L"PATH", old, MAX_PATH_LONG);
    if (n > 0)
        _snwprintf(combined, MAX_PATH_LONG * 2, L"%ls;%ls", dir, old);
    else
        _snwprintf(combined, MAX_PATH_LONG * 2, L"%ls", dir);

    set_env(L"PATH", combined);
}

int main(void)
{
    wchar_t buf[MAX_PATH_LONG];
    wchar_t bin[MAX_PATH_LONG];
    wchar_t shared[MAX_PATH_LONG];
    wchar_t lib[MAX_PATH_LONG];
    wchar_t tmp[MAX_PATH_LONG];

    if (!GetModuleFileNameW(NULL, g_app_dir, MAX_PATH_LONG)) {
        return 1;
    }
    if (wchar_t *slash = wcsrchr(g_app_dir, L'\\')) {
        *slash = L'\0';
    }

    join(bin, g_app_dir, L"bin");
    join(shared, g_app_dir, L"share");
    join(lib, g_app_dir, L"lib");

    /* Runtime layout: <app>\bin\pythonw.exe + <app>\lib\python3.X */
    join(buf, bin, L"pythonw.exe");
    if (!file_exists(buf)) {
        log_line(L"pythonw.exe not found in bin\\ - incomplete installation");
        MessageBoxW(NULL, L"pythonw.exe is missing from the bin folder.\nThe installation looks incomplete, please reinstall Cine.",
                    L"Cine", MB_ICONERROR | MB_OK);
        return 1;
    }

    /* Python in this bundle keeps the Unix layout (bin/python.exe +
     * lib/pythonX.Y), so it finds its own stdlib from the executable path.
     * Setting PYTHONHOME would make it expect the Windows layout (\Lib) and
     * break stdlib discovery - only PYTHONPATH is needed for `import cine`. */
    set_env(L"PYTHONPATH", g_app_dir);
    set_env(L"PYTHONUTF8", L"1");
    set_env(L"PYTHONDONTWRITEBYTECODE", L"1");

    set_env(L"XDG_DATA_DIRS", shared);

    join(tmp, lib, L"girepository-1.0");
    set_env(L"GI_TYPELIB_PATH", tmp);

    join(tmp, shared, L"glib-2.0\\schemas");
    set_env(L"GSETTINGS_SCHEMA_DIR", tmp);

    join(tmp, lib, L"gdk-pixbuf-2.0\\2.10.0\\loaders");
    set_env(L"GDK_PIXBUF_MODULEDIR", tmp);

    join(tmp, lib, L"gdk-pixbuf-2.0\\2.10.0\\loaders.cache");
    set_env(L"GDK_PIXBUF_MODULE_FILE", tmp);

    join(tmp, g_app_dir, L"etc\\fonts\\fonts.conf");
    if (file_exists(tmp)) {
        set_env(L"FONTCONFIG_FILE", tmp);
        join(tmp, g_app_dir, L"etc\\fonts");
        set_env(L"FONTCONFIG_PATH", tmp);
    }

    /* GLArea and libmpv's opengl render API need a GL renderer. */
    if (GetEnvironmentVariableW(L"GSK_RENDERER", NULL, 0) == 0) {
        set_env(L"GSK_RENDERER", L"gl");
    }

    /* bin\ also carries libmpv-2.dll and yt-dlp.exe (mpv looks it up on PATH). */
    prepend_path(bin);

    /* Forward the original arguments minus argv[0]. */
    const wchar_t *cmd = GetCommandLineW();
    const wchar_t *p = cmd;
    if (*p == L'"') {
        p++;
        while (*p && *p != L'"')
            p++;
        if (*p == L'"')
            p++;
    } else {
        while (*p && *p != L' ' && *p != L'\t')
            p++;
    }
    while (*p == L' ' || *p == L'\t')
        p++;

    wchar_t exe[MAX_PATH_LONG];
    wchar_t script[MAX_PATH_LONG];
    join(exe, bin, L"pythonw.exe");
    join(script, g_app_dir, L"cine_win.py");

    size_t cmd_len = wcslen(exe) + wcslen(script) + wcslen(p) + 16;
    wchar_t *cmdline = (wchar_t *)calloc(cmd_len, sizeof(wchar_t));
    if (!cmdline) {
        return 1;
    }
    _snwprintf(cmdline, cmd_len, L"\"%ls\" \"%ls\" %ls", exe, script, p);

    STARTUPINFOW si;
    PROCESS_INFORMATION pi;
    ZeroMemory(&si, sizeof(si));
    si.cb = sizeof(si);
    ZeroMemory(&pi, sizeof(pi));

    if (!CreateProcessW(exe, cmdline, NULL, NULL, FALSE, 0, NULL, g_app_dir, &si, &pi)) {
        wchar_t msg[MAX_PATH_LONG];
        _snwprintf(msg, MAX_PATH_LONG, L"CreateProcess failed (%lu)", GetLastError());
        log_line(msg);
        MessageBoxW(NULL, L"Failed to start Cine.\nSee cine-launcher.log for details.",
                    L"Cine", MB_ICONERROR | MB_OK);
        free(cmdline);
        return 1;
    }

    free(cmdline);
    CloseHandle(pi.hThread);

    /* Keep the launcher alive so exit codes and drag & drop hand-off work. */
    WaitForSingleObject(pi.hProcess, INFINITE);

    DWORD code = 1;
    GetExitCodeProcess(pi.hProcess, &code);
    CloseHandle(pi.hProcess);

    return (int)code;
}
