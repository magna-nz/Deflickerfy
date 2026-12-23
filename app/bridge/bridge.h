#pragma once
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

typedef struct DfEngine DfEngine;
/// a frame with the given number, and the number of bytes from one row to the next
typedef const uint8_t *_Nonnull (*DfGet)(void *_Nullable context, size_t frame, size_t *_Nonnull stride);

/// NULL when it fails; error then says why
DfEngine *_Nullable df_new(size_t width, size_t height, bool protect_motion, char *_Nonnull error, size_t room);
void df_free(DfEngine *_Nonnull);
/// the next frame, as rows of blue, green, red, unused
void df_look(DfEngine *_Nonnull, const uint8_t *_Nonnull bgra, size_t stride);
/// no more frames will come
void df_end(DfEngine *_Nonnull);
/// frames 0..<ready can be made now
size_t df_ready(const DfEngine *_Nonnull);
/// works out the next stretch; false when more frames are needed first, or all is done
bool df_step(DfEngine *_Nonnull);
/// makes one frame, in order; asks for originals at most 8 before or after it. True when something was changed
bool df_make(DfEngine *_Nonnull, size_t frame, DfGet _Nonnull, void *_Nullable context, uint8_t *_Nonnull out, size_t stride);

/// turns HDR frames into ordinary ones; pq: the PQ kind, not HLG
typedef struct DfHdr DfHdr;
DfHdr *_Nonnull df_hdr_new(bool pq);
void df_hdr_free(DfHdr *_Nonnull);
/// from red, green, blue, unused with 16 bits each to blue, green, red, unused with 8
void df_hdr_frame(const DfHdr *_Nonnull, const uint8_t *_Nonnull wide, size_t gap, uint8_t *_Nonnull out, size_t stride, size_t width, size_t height);
