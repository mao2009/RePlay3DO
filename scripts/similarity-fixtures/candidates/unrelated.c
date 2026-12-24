/* Synthetic candidate: unrelated ring buffer code. */
#include <stddef.h>

struct ring_buffer {
    unsigned char *data;
    size_t capacity;
    size_t head;
    size_t tail;
};

void ring_init(struct ring_buffer *ring, unsigned char *storage, size_t capacity)
{
    ring->data = storage;
    ring->capacity = capacity;
    ring->head = 0;
    ring->tail = 0;
}

int ring_push(struct ring_buffer *ring, unsigned char value)
{
    size_t next = (ring->head + 1) % ring->capacity;
    if (next == ring->tail) {
        return -1;
    }
    ring->data[ring->head] = value;
    ring->head = next;
    return 0;
}
