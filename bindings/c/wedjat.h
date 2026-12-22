/*
 * SPDX-License-Identifier: AGPL-3.0-only
 * Copyright (C) 2026 Mena Nabil Habib
 *
 * Wedjat C API. Link with the wedjat library (wedjat.dll / libwedjat.so / libwedjat.dylib).
 *
 * A search is described with the same options as the wedjat-cli program, given as a JSON
 * array of strings, for example:  ["--text", "invoice AND paid", "--name", "*.pdf", "C:\\Docs"]
 * Results come back as JSON text (UTF-8). Free every returned string with wedjat_string_free
 * and every search with wedjat_search_free.
 *
 * A search may be used from several threads at once (for example, one waits for events while
 * another cancels), but nothing may use it during or after wedjat_search_free.
 */
#ifndef WEDJAT_H
#define WEDJAT_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct WedjatSearch WedjatSearch;

/* The library version, e.g. "0.1.0". Static: do not free. */
const char *wedjat_version(void);

/* Starts a search. Returns NULL and sets *error (free it) when the options are wrong. */
WedjatSearch *wedjat_search_start(const char *args_json, char **error);

/* Waits up to timeout_ms for the next event; returns NULL on timeout or after the last event.
 * Events: {"type":"found","item":{...}}, {"type":"message","message":{...}},
 *         {"type":"finished","stats":{...}} (always last). */
char *wedjat_search_next(WedjatSearch *search, uint32_t timeout_ms);

/* Asks the search to stop; a "finished" event still follows. */
void wedjat_search_cancel(WedjatSearch *search);

/* Stops (if needed) and releases a search; waits until its threads have ended. */
void wedjat_search_free(WedjatSearch *search);

/* Runs a search to the end: {"items":[...],"messages":[...],"stats":{...}}. */
char *wedjat_search_run(const char *args_json, char **error);

/* Releases a string returned by this library. */
void wedjat_string_free(char *s);

#ifdef __cplusplus
}
#endif

#endif /* WEDJAT_H */
