/* block comment with "quote and 'char and ZQBLOCKMARKER */
#define VALUE 0x10UL
static const char *text = "escaped \" quote and // not a comment";
static char quote = '\'';
static char newline = '\n';
static char hexchar = '\x41';
static unsigned long long big = 18446744073709551615ULL;
static int leading_zero = 0755; /* octal in C */
// line comment with ZQLINEMARKER
static double fraction = 1.5e-3;
