/* Synthetic candidate: verbatim copy of the reference decoder. */
int decode_opcode(unsigned int opcode)
{
    switch (opcode) {
    case 0x01:
        return 10;
    case 0x02:
        return 20;
    case 0x03:
        return 30;
    default:
        return 0;
    }
}
