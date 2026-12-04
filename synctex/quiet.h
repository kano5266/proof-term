/* proof-term: the SyncTeX parser prints warnings to stdout and stderr ("SyncTeX Warning: No tag for …"), which would
   land on the reader's screen. Included before its sources (build.rs), this drops them; writes to files go through. */
#include <stdio.h>
#include <stdarg.h>
static int proof_term_quiet_vfprintf(FILE *f, const char *format, va_list args) {
    return (f == stdout || f == stderr) ? 0 : vfprintf(f, format, args);
}
static int proof_term_quiet_fprintf(FILE *f, const char *format, ...) {
    va_list args;
    va_start(args, format);
    int n = proof_term_quiet_vfprintf(f, format, args);
    va_end(args);
    return n;
}
static int proof_term_quiet_fputs(const char *s, FILE *f) {
    return (f == stdout || f == stderr) ? 0 : fputs(s, f);
}
static int proof_term_quiet_printf(const char *format, ...) { (void)format; return 0; }
#define vfprintf proof_term_quiet_vfprintf
#define fprintf proof_term_quiet_fprintf
#define printf proof_term_quiet_printf
#define fputs proof_term_quiet_fputs
