using System.Globalization;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace Dsx.Settings.Core;

/// <summary>What a subsystem's program says of its installed systems, one line of JSON.</summary>
public sealed record Report(
    [property: JsonPropertyName("version")] string Version,
    [property: JsonPropertyName("unreachable")] bool Unreachable,
    [property: JsonPropertyName("instances")] IReadOnlyList<Instance> Instances)
{
    public static Report Parse(string line) =>
        JsonSerializer.Deserialize<Report>(line) ?? throw new JsonException("an empty report");
}

/// <summary>One installed system.</summary>
public sealed record Instance(
    [property: JsonPropertyName("id")] string Id,
    [property: JsonPropertyName("name")] string Name,
    [property: JsonPropertyName("sandbox")] bool Sandbox,
    [property: JsonPropertyName("default")] bool Default,
    [property: JsonPropertyName("state")] string State,
    [property: JsonPropertyName("problem")] string Problem,
    [property: JsonPropertyName("options")] IReadOnlyList<Option> Options,
    [property: JsonPropertyName("shares")] IReadOnlyList<Share> Shares,
    [property: JsonPropertyName("folders")] IReadOnlyList<string> Folders,
    [property: JsonPropertyName("ports")] IReadOnlyList<Port> Ports);

/// <summary>A setting of a system: a switch, which is "on" or "off", or a text.</summary>
public sealed record Option(
    [property: JsonPropertyName("name")] string Name,
    [property: JsonPropertyName("switch")] bool IsSwitch,
    [property: JsonPropertyName("value")] string Value);

/// <summary>The host's drives or one of its standard folders, and whether the system sees it.</summary>
public sealed record Share(
    [property: JsonPropertyName("name")] string Name,
    [property: JsonPropertyName("on")] bool On);

/// <summary>A port of a system, and where the host's programs reach it. It is of TCP where nothing says
/// that it is of UDP.</summary>
public sealed record Port(
    [property: JsonPropertyName("port")] int Number,
    [property: JsonPropertyName("program")] string Program,
    [property: JsonPropertyName("listening")] bool Listening,
    [property: JsonPropertyName("open")] bool Open,
    [property: JsonPropertyName("host_port")] int HostPort,
    [property: JsonPropertyName("taken")] bool Taken,
    [property: JsonPropertyName("changeable")] bool Changeable,
    [property: JsonPropertyName("udp")] bool Udp = false)
{
    /// <summary>What tells it from the others of its system, and the word a subsystem's program knows it
    /// by.</summary>
    [JsonIgnore]
    public string Word => Number.ToString(CultureInfo.InvariantCulture) + (Udp ? "/udp" : "");
}
