using System.Globalization;
using System.Text.Json;

namespace Dsx.Settings.Core;

/// <summary>Looks up a text in the user's language.</summary>
public interface ITextSource
{
    string Get(string key);
}

/// <summary>The texts of one language, from its table in <c>apps/settings/texts</c>. A key that
/// table lacks is read in English, and one that English lacks is given back.</summary>
public sealed class Texts : ITextSource
{
    private readonly Dictionary<string, string> _texts;

    public Texts(UiLanguage language)
    {
        _texts = Table(UiLanguage.English);
        foreach (var text in Table(language))
        {
            _texts[text.Key] = text.Value;
        }
    }

    public string Get(string key) => _texts.TryGetValue(key, out var text) ? text : key;

    /// <summary>What the table of <paramref name="language"/> itself has.</summary>
    public static Dictionary<string, string> Table(UiLanguage language)
    {
        using var stream = typeof(Texts).Assembly.GetManifestResourceStream($"texts/{language.Tag}.json")
            ?? throw new InvalidOperationException($"the app was built without its texts in {language.Tag}");
        return JsonSerializer.Deserialize<Dictionary<string, string>>(stream) ?? new Dictionary<string, string>();
    }
}

/// <summary>The words a screen reader says where the words on screen are not enough: a switch that
/// every row repeats, and a notice bar that opens.</summary>
public static class AccessibleText
{
    /// <summary>What a control does and whose it is, such as "On, Documents".</summary>
    public static string ItemName(ITextSource text, string does, string item) =>
        string.Format(CultureInfo.CurrentCulture, text.Get("Item_Name"), does, item);

    /// <summary>What a notice bar says, as one sentence to read out: its title, then its
    /// message. Either can be empty.</summary>
    public static string Notice(ITextSource text, string? title, string? message)
    {
        title = title?.Trim() ?? "";
        message = message?.Trim() ?? "";
        if (title.Length == 0 || message.Length == 0)
        {
            return title.Length > 0 ? title : message;
        }
        return string.Format(CultureInfo.CurrentCulture, text.Get("Notice"), title, message);
    }
}
