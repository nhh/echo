#:project ../../wowts3/src/WowTs3.Core/WowTs3.Core.csproj
#:property TargetFramework=net10.0
#:property NoWarn=$(NoWarn);CA1416

// Erzeugt die Referenzen fuer den Rust-Port der Decoder fuer AC-3, E-AC-3 und
// DTS (echo-240) mit dem echten C#-Decoder von echo. Braucht den
// C#-Vorgaenger (nicht oeffentlich) in ../wowts3 neben diesem Repository; die
// erzeugten Dateien liegen fertig in tests/fixtures/csharp/codec.
// Aufruf: dotnet run tools/gen-codec-fixtures.cs -- <ziel>
//
// Die Stroeme sind die Teststroeme des C#-Vorgaengers (von ffmpeg aus
// Testsignalen kodiert, kein Filmton). Je Strom entstehen:
//   <strom>.frames        je Rahmen ein FNV-1a-Hash (64 Bit) der Ausgabe
//   <strom>.frame1.f32    die Ausgabe des zweiten Rahmens als f32 (LE)
//   <strom>.dither.frames wie .frames, mit Rauschen (nur einige Stroeme)
//   <strom>.mutations     je verfaelschtem Rahmen Ergebnis und Hash
// Die Verfaelschungen folgen einem SplitMix64 mit festem Startwert; der
// Rust-Test erzeugt dieselben Rahmen und vergleicht.
using System.Globalization;
using System.Reflection;
using System.Text;
using WowTs3.Core.Audio.Dolby;
using WowTs3.Core.Audio.Dts;

var target = Path.GetFullPath(args[0]);
var media = Path.GetFullPath(Path.Combine(AppContext.GetData("EntryPointFileDirectoryPath") as string ?? ".",
    "../../wowts3/tests/WowTs3.Core.Tests/Media"));
if (args.Length > 1)
{
    media = Path.GetFullPath(args[1]);
}

Directory.CreateDirectory(target);

const int MaxOutput = 4096 * 6;
var dolby = new (string File, int Cases, bool Dither)[]
{
    ("mono-32k.ac3", 200, false),
    ("stereo-48k.ac3", 200, true),
    ("stereo-coupling-44k.ac3", 200, false),
    ("surround-51.ac3", 200, false),
    ("stereo-48k.eac3", 800, false),
    ("surround-51.eac3", 800, true),
};
var dts = new (string File, int Cases)[] { ("stereo-44k.dts", 300), ("surround-51.dts", 300) };

foreach (var (file, cases, dither) in dolby)
{
    var stream = File.ReadAllBytes(Path.Combine(media, "ac3", file));
    File.WriteAllBytes(Path.Combine(target, file), stream);
    var frames = SplitDolby(stream);
    Reference(file, frames, () => Dolby(dither: false));
    if (dither)
    {
        WriteFrames(file + ".dither.frames", frames, Dolby(dither: true));
    }

    Mutations(file, frames, cases, isDts: false, () => Dolby(dither: false));
}

foreach (var (file, cases) in dts)
{
    var stream = File.ReadAllBytes(Path.Combine(media, "dts", file));
    File.WriteAllBytes(Path.Combine(target, file), stream);
    var frames = SplitDts(stream);
    Reference(file, frames, () => Dts());
    Mutations(file, frames, cases, isDts: true, () => Dts());
}

Console.WriteLine($"Referenzen in {target}");
return;

Decoder Dolby(bool dither)
{
    var decoder = new Ac3Decoder();
    typeof(Ac3Decoder).GetProperty("WithDither", BindingFlags.NonPublic | BindingFlags.Instance)!.SetValue(decoder, dither);
    return new Decoder(decoder.Decode, () => (decoder.SampleRate, decoder.Channels, decoder.Samples));
}

Decoder Dts()
{
    var decoder = new DtsDecoder();
    return new Decoder(decoder.Decode, () => (decoder.SampleRate, decoder.Channels, decoder.Samples));
}

void Reference(string file, List<byte[]> frames, Func<Decoder> make)
{
    WriteFrames(file + ".frames", frames, make());
    var decoder = make();
    var pcm = new float[MaxOutput];
    decoder.Decode(frames[0], pcm);
    if (!decoder.Decode(frames[1], pcm))
    {
        throw new InvalidOperationException(file + ": Rahmen 1 dekodiert nicht");
    }

    var (_, channels, samples) = decoder.Shape();
    File.WriteAllBytes(Path.Combine(target, file + ".frame1.f32"), Bytes(pcm.AsSpan(0, channels * samples)));
}

void WriteFrames(string name, List<byte[]> frames, Decoder decoder)
{
    var text = new StringBuilder();
    var pcm = new float[MaxOutput];
    foreach (var frame in frames)
    {
        if (!decoder.Decode(frame, pcm))
        {
            throw new InvalidOperationException(name + ": ein Rahmen dekodiert nicht");
        }

        var (rate, channels, samples) = decoder.Shape();
        text.Append(CultureInfo.InvariantCulture, $"{rate} {channels} {samples} {Fnv(Bytes(pcm.AsSpan(0, channels * samples))):x16}\n");
    }

    File.WriteAllText(Path.Combine(target, name), text.ToString());
}

/// Je Fall: frischer Decoder, der Rahmen davor sauber, der verfaelschte, der
/// danach sauber. Festgehalten wird, wie die beiden letzten ausgehen
/// (o = dekodiert, e = abgelehnt, x = Ausnahme in C#), und ein Hash ueber
/// den ganzen Ausgabepuffer nach beiden, der vorher mit 0,25 gefuellt war:
/// so zaehlt auch, ob ein abgelehnter Rahmen Stille schreibt oder nichts.
void Mutations(string file, List<byte[]> frames, int cases, bool isDts, Func<Decoder> make)
{
    var random = new SplitMix64(0xEC40_0240UL + (ulong)file.Length);
    var text = new StringBuilder();
    for (var i = 0; i < cases; i++)
    {
        var (index, mutated) = Mutate(frames, random, isDts);
        var decoder = make();
        var pcm = new float[MaxOutput];
        decoder.Decode(frames[index - 1], pcm);
        Array.Fill(pcm, 0.25f);
        char first;
        try
        {
            first = decoder.Decode(mutated, pcm) ? 'o' : 'e';
        }
        catch (Exception)
        {
            text.Append("x\n");
            continue;
        }

        var hash = Fnv(Bytes(pcm));
        Array.Fill(pcm, 0.25f);
        var second = decoder.Decode(frames[index + 1], pcm) ? 'o' : 'e';
        hash = Fnv(Bytes(pcm), hash);
        text.Append(CultureInfo.InvariantCulture, $"{first}{second} {hash:x16}\n");
    }

    File.WriteAllText(Path.Combine(target, file + ".mutations"), text.ToString());
}

static (int Index, byte[] Frame) Mutate(List<byte[]> frames, SplitMix64 random, bool isDts)
{
    var index = 1 + (int)(random.Next() % (ulong)(frames.Count - 2));
    var bytes = frames[index].ToArray();
    var length = bytes.Length;
    var nearHeader = random.Next() % 2 == 0;
    var low = nearHeader ? (isDts ? 4 : 5) : (isDts ? 16 : 8);
    var high = nearHeader ? Math.Min(length - 2, 40) : length - 2;
    var flips = nearHeader ? 1 : 1 + (int)(random.Next() % 3);
    for (var i = 0; i < flips; i++)
    {
        var bit = (low * 8) + (int)(random.Next() % (ulong)((high - low) * 8));
        bytes[bit >> 3] ^= (byte)(0x80 >> (bit & 7));
    }

    if (!isDts)
    {
        // Die Pruefsumme passt wieder, damit der Fehler bis in den Decoder kommt.
        var crc = Crc16(bytes.AsSpan(2, length - 4));
        bytes[length - 2] = (byte)(crc >> 8);
        bytes[length - 1] = (byte)crc;
    }

    return (index, bytes);
}

static List<byte[]> SplitDolby(byte[] stream)
{
    var frames = new List<byte[]>();
    var offset = 0;
    while (Ac3Header.TryRead(stream.AsSpan(offset), out var header) && offset + header.FrameBytes <= stream.Length)
    {
        frames.Add(stream.AsSpan(offset, header.FrameBytes).ToArray());
        offset += header.FrameBytes;
    }

    return frames;
}

static List<byte[]> SplitDts(byte[] stream)
{
    var frames = new List<byte[]>();
    var offset = 0;
    while (DtsHeader.TryRead(stream.AsSpan(offset), out var header) && offset + header.FrameBytes <= stream.Length)
    {
        frames.Add(stream.AsSpan(offset, header.FrameBytes).ToArray());
        offset += header.FrameBytes;
    }

    return frames;
}

static byte[] Bytes(ReadOnlySpan<float> values)
{
    var bytes = new byte[values.Length * 4];
    for (var i = 0; i < values.Length; i++)
    {
        BitConverter.TryWriteBytes(bytes.AsSpan(i * 4), values[i]);
    }

    return bytes;
}

static ulong Fnv(byte[] bytes, ulong hash = 0xcbf29ce484222325)
{
    foreach (var b in bytes)
    {
        hash = (hash ^ b) * 0x100000001b3;
    }

    return hash;
}

static int Crc16(ReadOnlySpan<byte> data)
{
    var crc = 0;
    foreach (var b in data)
    {
        crc ^= b << 8;
        for (var bit = 0; bit < 8; bit++)
        {
            crc = (crc & 0x8000) != 0 ? ((crc << 1) ^ 0x8005) & 0xffff : (crc << 1) & 0xffff;
        }
    }

    return crc;
}

delegate bool DecodeFrame(ReadOnlySpan<byte> frame, Span<float> output);

sealed record Decoder(DecodeFrame Decode, Func<(int Rate, int Channels, int Samples)> Shape);

sealed class SplitMix64(ulong seed)
{
    private ulong _state = seed;

    public ulong Next()
    {
        _state += 0x9E3779B97F4A7C15;
        var z = _state;
        z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9;
        z = (z ^ (z >> 27)) * 0x94D049BB133111EB;
        return z ^ (z >> 31);
    }
}
