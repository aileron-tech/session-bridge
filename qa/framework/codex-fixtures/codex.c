/* QA stand-in for a native Codex client (#82): its ps line starts with
 * the program "codex". Appends {"pid","argv"} to $SB_QA_CLIENT_LOGS/clients.jsonl,
 * exits at once with SB_QA_CLIENT_EXIT=1, else waits until SIGTERM. */
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
static void quit(int s) { (void)s; _exit(0); }
int main(int argc, char **argv) {
  const char *dir = getenv("SB_QA_CLIENT_LOGS");
  if (!dir) dir = getenv("SB_QA_DIR");
  if (!dir) dir = "/tmp";
  char path[4096];
  snprintf(path, sizeof path, "%s/clients.jsonl", dir);
  FILE *f = fopen(path, "a");
  if (f) {
    fprintf(f, "{\"pid\": %d, \"argv\": [", (int)getpid());
    for (int i = 1; i < argc; i++) {
      fputc('"', f);
      for (const char *c = argv[i]; *c; c++) {
        if (*c == '"' || *c == '\\') fputc('\\', f);
        if (*c == '\n') { fputs("\\n", f); continue; }
        fputc(*c, f);
      }
      fputc('"', f);
      if (i + 1 < argc) fputs(", ", f);
    }
    fputs("]}\n", f);
    fclose(f);
  }
  const char *e = getenv("SB_QA_CLIENT_EXIT");
  if (e && strcmp(e, "1") == 0) return 0;
  signal(SIGTERM, quit);
  for (;;) pause();
}
