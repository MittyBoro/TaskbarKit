using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace TaskbarKit.Editor;

internal sealed record Choice(string Key, string Label);
internal sealed record Field(string Key, string Label, int Selected, Choice[] Choices, bool Checkbox = false);
internal sealed record ChargeDevice(string Id, string Name);
internal sealed record Card(string Key, string Label, string Glyph, bool Right, bool Enabled, bool Sensor, Field[] Fields, ChargeDevice[]? Devices = null);
internal sealed record Snapshot(Card[] Cards, bool? Startup, string? Error);
internal sealed record Edit(string Op, string? Key = null, string? Value = null, bool? Enabled = null, bool? Right = null, string? Before = null, string? Target = null);

[JsonSourceGenerationOptions(PropertyNamingPolicy = JsonKnownNamingPolicy.CamelCase, DefaultIgnoreCondition = JsonIgnoreCondition.WhenWritingNull)]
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
            received(JsonSerializer.Deserialize(line, Protocol.Default.Snapshot) ?? throw new InvalidDataException("Пустой ответ приложения."));
    }
}
