using System.Text.Json;

namespace Dsx.Settings.Licences;

/// <summary>The words of the licence screen in the app's language. They come from a table of their own
/// (<c>apps/settings/common/licences/texts</c>), which the settings apps of every host read. A test sees to it
/// that every table has every word.</summary>
public sealed class LicenceWords
{
    private readonly Dictionary<string, string> _words;

    public LicenceWords(string language)
    {
        Language = language;
        using var stream = Table(language) ?? Table("en")
            ?? throw new InvalidOperationException("the app was built without the words of its licence screen");
        _words = JsonSerializer.Deserialize<Dictionary<string, string>>(stream) ?? new Dictionary<string, string>();
    }

    /// <summary>The tag of the language they are in, which the purposes of the works are read in as well.</summary>
    public string Language { get; }

    public string this[string key] => _words.TryGetValue(key, out var word) ? word : key;

    public string Fill(string key, object value) => this[key].Replace("{0}", value.ToString());

    /// <summary>A licence by its own name, with the words between the names of several in this language.</summary>
    public string Licence(string name) => name
        .Replace(" OR ", $" {this["Or"]} ").Replace(" AND ", $" {this["And"]} ").Replace(" WITH ", $" {this["With"]} ");

    private static System.IO.Stream? Table(string language) =>
        typeof(LicenceWords).Assembly.GetManifestResourceStream($"licences/{language}.json");
}
