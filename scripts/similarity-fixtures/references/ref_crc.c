/* Synthetic reference: byte checksum with characteristic constants. */
unsigned int checksum_block(const unsigned char *data, unsigned int len)
{
    unsigned int crc = 0x5A17C3E9;
    unsigned int i = 0;
    while (i < len) {
        unsigned int byte = data[i];
        if (byte & 1u) {
            crc = (crc >> 8) ^ 0x9E3779B9;
        } else {
            crc = (crc >> 8) ^ (byte << 24);
        }
        crc ^= byte;
        i++;
    }
    return crc;
}
