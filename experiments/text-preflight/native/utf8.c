/* Same checked UTF-8 helper as the frozen Plasmite source. */
#include <stdint.h>
#include <stddef.h>
#include <string.h>
int event_valid_utf8(const char *text, size_t len)
{
        const unsigned char *p = (const unsigned char *)text;
        while (len) {
                if (len >= sizeof(uint64_t)) {
                        uint64_t word;
                        memcpy(&word, p, sizeof(word));
                        if ((word & UINT64_C(0x8080808080808080)) == 0) {
                                p += sizeof(word);
                                len -= sizeof(word);
                                continue;
                        }
                }
                unsigned c = *p++;
                --len;
                if (c < 0x80) continue;
                unsigned count, lo = 0x80, hi = 0xbf;
                if (c >= 0xc2 && c <= 0xdf) count = 1;
                else if (c >= 0xe0 && c <= 0xef) {
                        count = 2;
                        if (c == 0xe0) lo = 0xa0;
                        if (c == 0xed) hi = 0x9f;
                } else if (c >= 0xf0 && c <= 0xf4) {
                        count = 3;
                        if (c == 0xf0) lo = 0x90;
                        if (c == 0xf4) hi = 0x8f;
                } else return 0;
                if (len < count || p[0] < lo || p[0] > hi) return 0;
                for (unsigned i = 1; i < count; ++i) {
                        if (p[i] < 0x80 || p[i] > 0xbf) return 0;
                }
                p += count;
                len -= count;
        }
        return 1;
}

