using System.Text.Json;
using System.Text.Json.Serialization;
using Microsoft.UI.Xaml.Media;
using Windows.UI;

namespace Wuhui;

internal static class Design
{
    static JsonElement Load(string path) =>
        JsonDocument
            .Parse(File.ReadAllBytes(Path.Combine(AppContext.BaseDirectory, path)))
            .RootElement;

    public static readonly JsonElement Product = Load("product.json"),
        Tokens = Load("design/tokens.json"),
        Words = Load("design/strings.json");
    public static readonly string Name = Product.GetProperty("name").GetString()!,
        Latin = Product.GetProperty("latin").GetString()!;
    public static readonly string Outline = Load("design/wordmark.json")
        .GetProperty("d")
        .GetString()!;

    public static JsonElement At(string path) =>
        path.Split('.').Aggregate(Tokens, (parent, key) => parent.GetProperty(key));

    public static int Discs(double centi) =>
        (int)Math.Round(centi / 100d, MidpointRounding.AwayFromZero);

    public static double N(string path) => At(path).GetDouble();

    public static string T(string key, params (string, object)[] values) =>
        values.Aggregate(Words.GetProperty(key).GetString()!, (s, v) =>
            s.Replace("{" + v.Item1 + "}", v.Item2.ToString())
        );

    public static Color ColorOf(string path)
    {
        var hex = At(path).GetString()!.AsSpan(1);
        return Color.FromArgb(
            hex.Length == 8 ? Convert.ToByte(hex[6..8].ToString(), 16) : (byte)255,
            Convert.ToByte(hex[..2].ToString(), 16),
            Convert.ToByte(hex[2..4].ToString(), 16),
            Convert.ToByte(hex[4..6].ToString(), 16)
        );
    }
}

internal sealed record Preferences(
    string Theme = "system",
    bool Legal = true,
    bool Suggest = false,
    bool Coordinates = true,
    bool Details = false,
    bool Sound = false,
    string[]? Remotes = null,
    string? Black = null,
    string? White = null
)
{
    static string FileName => Path.Combine(Installation.Data, "preferences.json");

    public static Preferences Load()
    {
        try
        {
            return JsonSerializer.Deserialize(
                File.ReadAllBytes(FileName),
                Formats.Default.Preferences
            ) ?? new();
        }
        catch (Exception e) when (e is IOException or JsonException or UnauthorizedAccessException)
        {
            return new();
        }
    }

    public void Save()
    {
        Library.Write(
            FileName,
            JsonSerializer.SerializeToUtf8Bytes(this, Formats.Default.Preferences)
        );
    }
}

[JsonSerializable(typeof(Preferences))]
internal partial class Formats : JsonSerializerContext { }
