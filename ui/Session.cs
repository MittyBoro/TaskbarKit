using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace TaskbarKit.Editor;

internal sealed record Choice(string Key, string Label);
internal sealed record LibraryChoice(string Key, string Label, Choice? Reading = null, string? Group = null);
internal sealed record Field(string Key, string Label, int Selected, Choice[] Choices, bool Toggle = false, bool Hidden = false);
internal sealed record ChargeDevice(string Id, string Name, bool Visible = true);
internal sealed record TileImage(int Width, int Height, int Dpi, bool Light, uint[] Pixels);
internal sealed record Card(string Key, string Label, string Glyph, int Panel, bool Enabled, Field[] Fields, string Slot, bool Battery, TileImage? Preview, ChargeDevice[]? Devices = null, bool Spacer = false, bool FullHeightOnly = false, bool SortedBattery = false, bool Separator = false);
internal sealed record PanelOptions(int Id, string? Name, bool Right, string Scope, string[] Screens, string Align);
internal sealed record Snapshot(string Language, string Locale, Choice[] Monitors, int? Start, PanelOptions[] Panels, Card[] Cards, LibraryChoice[] Library, bool? Startup, string? Error, string? Message);
internal sealed record Edit(string Op, string? Key = null, string? Value = null, bool? Enabled = null, bool? Right = null, string? Before = null, string? Target = null, string? Slot = null, int? Panel = null, int[]? Order = null);

[JsonSourceGenerationOptions(PropertyNamingPolicy = JsonKnownNamingPolicy.CamelCase, DefaultIgnoreCondition = JsonIgnoreCondition.WhenWritingNull)]
[JsonSerializable(typeof(string))]
[JsonSerializable(typeof(string[]))]
[JsonSerializable(typeof(Edit))]
[JsonSerializable(typeof(Snapshot))]
internal partial class Protocol : JsonSerializerContext { }

internal sealed class Session
{
    private readonly StreamWriter output = new(Console.OpenStandardOutput(), new UTF8Encoding(false)) { AutoFlush = true };

    internal void Send(Edit edit) => output.WriteLine(JsonSerializer.Serialize(edit, Protocol.Default.Edit));

    // Anonymous Windows pipes are synchronous. Keep blocking reads off the XAML dispatcher.
    internal static void Read(Action<Snapshot> received)
    {
        using var input = new StreamReader(Console.OpenStandardInput(), Encoding.UTF8);
        while (input.ReadLine() is { } line)
            received(JsonSerializer.Deserialize(line, Protocol.Default.Snapshot) ?? throw new InvalidDataException(Strings.Pick("Empty response from the application.", "Пустой ответ приложения.")));
    }
}
