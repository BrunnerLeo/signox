"""Decode and classify complete Android screen captures of the test fixtures."""
import gzip
import struct
import zlib


def classify(rgb):
    # The same clip can be decoded with different colour matrices. Identify
    # the saturated fixture colours by channel separation. Keep white, grey,
    # dark frames and other foreground content distinct.
    r, g, b = rgb
    if max(rgb) < 45:
        return "black"
    if r > 180 and g > 125 and b < 105 and r > g:
        return "poster"
    if r >= 160 and r - max(g, b) > 85:
        return "red"
    if b >= 160 and b - max(r, g) > 80:
        return "blue"
    if g >= 115 and g - r > 65 and g - b > 45:
        return "green"
    return str(rgb)


class Frame:
    def __init__(self, adb):
        # A raw 1080p frame is over 8 MiB and can be truncated by adb.
        # Older system images may only have raw screencap.
        for compress in (True, True, False):
            data = adb("exec-out", "screencap | gzip -1" if compress else "screencap", raw=True)
            if compress:
                try:
                    data = gzip.decompress(data)
                except (OSError, EOFError, zlib.error):
                    continue
            if len(data) < 12:
                continue
            self.width, self.height, fmt = struct.unpack("<III", data[:12])
            offset = len(data) - self.width * self.height * 4
            if fmt in (1, 2) and self.width and self.height and offset in (12, 16):
                self.data = data[offset:]
                return
        raise RuntimeError("adb did not return a complete RGBA frame")

    def at(self, x, y):
        i = (int(y * (self.height - 1)) * self.width + int(x * (self.width - 1))) * 4
        return tuple(self.data[i:i + 3])

    def colour(self, x=0.5, y=None):
        """Use the upper band with no moving square in either aspect ratio."""
        if y is None:
            landscape = 0.5 - 0.34 * min(1, self.width * 9 / (self.height * 16))
            portrait = 0.5 - 0.34 * min(1, self.width * 16 / (self.height * 9))
            if classify(self.at(x, portrait)) == "green":
                return "green"
            y = landscape
        return classify(self.at(x, y))

    def quarter_turn_colour(self):
        """The same sample band on a 16:9 video turned clockwise 90 degrees."""
        width = min(1, self.height * 9 / (self.width * 16))
        return self.colour(0.5 + 0.34 * width, 0.5)
