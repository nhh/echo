# Kleine Testvideos

Aus den Testbildern von ffmpeg, also ohne fremde Rechte:

```
SRC="-f lavfi -i testsrc2=size=160x90:rate=15:duration=2 -f lavfi -i sine=440:duration=2"
ffmpeg $SRC -c:v libx264 -pix_fmt yuv420p -g 15 -c:a aac -b:a 48k quer.mp4
ffmpeg $SRC -c:v libx265 -pix_fmt yuv420p -g 15 -c:a libopus -b:a 48k quer.mkv
ffmpeg -display_rotation:v:0 -90 -i quer.mp4 -c copy hochkant.mp4
```
