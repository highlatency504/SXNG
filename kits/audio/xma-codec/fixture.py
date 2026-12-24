PACKET_BYTES = 2048
FRAME_STARTS = 16
NORMAL_FRAMES = 3520
DRAINED_FRAMES = 8128


def silent_packet(channels: int, frames: int = FRAME_STARTS, skip_packets: int = 0) -> bytes:
    if channels not in (1, 2) or not 1 <= frames <= 63 or not 0 <= skip_packets <= 255:
        raise ValueError("Invalid XMA2 silent fixture parameters")

    packet = bytearray(PACKET_BYTES)
    position = 0

    def put(value: int, width: int) -> None:
        nonlocal position
        if not 0 <= value < 1 << width or position + width > len(packet) * 8:
            raise ValueError("Invalid fixture bit field")
        for bit in range(width - 1, -1, -1):
            packet[position // 8] |= ((value >> bit) & 1) << (7 - position % 8)
            position += 1

    put(frames, 6)
    put(0, 15)
    put(0, 3)
    put(skip_packets, 8)
    for frame_index in range(frames):
        length = 31 if channels == 1 else 36
        put(length, 15)
        put(1, 1)
        put(0, 1)
        if channels == 2:
            put(0, 1)
        put(0, 8)
        put(0, 1)
        put(0, 1)
        put(0, 1)
        if channels == 2:
            put(0, 1)
            put(1, 1)
            put(0, 1)
        put(0, channels)
        put(0, 1)
        put(int(frame_index + 1 < frames), 1)

    return bytes(packet)
