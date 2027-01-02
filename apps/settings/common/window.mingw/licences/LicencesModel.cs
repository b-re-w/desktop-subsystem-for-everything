using System.Globalization;

namespace Dsx.Settings.Licences;

/// <summary>A row of the list. <see cref="Spoken"/> is what a screen reader says of it.</summary>
public abstract record LicenceRow(string Spoken);

/// <summary>The sentence the list opens with.</summary>
public sealed record ThanksRow(string Text) : LicenceRow(Text);

/// <summary>The name of a group of works, or a line that says that there are none.</summary>
public sealed record HeadingRow(string Text) : LicenceRow(Text);

public sealed record NothingRow(string Text) : LicenceRow(Text);

/// <summary>A work in the list: its name, whose it is, what it does and its licence. The large works have rows of
/// their own kind, which stand out.</summary>
public abstract record WorkRow(Work Work, string Detail, string Holders, string Licence, string Spoken) : LicenceRow(Spoken)
{
    public string Name => Work.Name;
    public string Version => Work.Version;
    public bool HasVersion => Work.Version.Length > 0;
    public bool HasDetail => Detail.Length > 0;
    public bool HasHolders => Holders.Length > 0;
}

public sealed record FoundationRow(Work Work, string Detail, string Holders, string Licence, string Spoken)
    : WorkRow(Work, Detail, Holders, Licence, Spoken);

public sealed record SmallRow(Work Work, string Detail, string Holders, string Licence, string Spoken)
    : WorkRow(Work, Detail, Holders, Licence, Spoken);

/// <summary>One list of works, as the screen shows it: everything in it, or what matches a search.</summary>
public sealed class WorksPage
{
    private static readonly string[] Groups = { "foundation", "part", "library" };
    private readonly LicenceWords _words;
    private readonly IReadOnlyList<Work> _works;
    private readonly bool _isFirst;
    private string _search = "";

    internal WorksPage(LicenceWords words, string title, IReadOnlyList<Work> works, bool isFirst, string missing = "")
    {
        _words = words;
        Title = title;
        _works = works;
        _isFirst = isFirst;
        Missing = missing;
        Rows = Shown();
    }

    public string Title { get; }

    /// <summary>Where the list should have been, when no folder has one.</summary>
    public string Missing { get; }

    public IReadOnlyList<LicenceRow> Rows { get; private set; }

    /// <summary>How many works the search found, in words; nothing without a search.</summary>
    public string Found { get; private set; } = "";

    /// <summary>What is searched for, in the names, the holders and the licences. Each word has to be in one of them.</summary>
    public string Search
    {
        get => _search;
        set
        {
            _search = value;
            Rows = Shown();
        }
    }

    private IReadOnlyList<LicenceRow> Shown()
    {
        var words = _search.Split(new[] { ' ' }, StringSplitOptions.RemoveEmptyEntries);
        var found = _works.Where(work => words.All(word => Has(work, word))).ToList();
        var rows = new List<LicenceRow>();
        if (Missing.Length > 0)
        {
            rows.Add(new HeadingRow(_words["Missing_Title"]));
            rows.Add(new NothingRow(_words.Fill("Missing_Text", Missing)));
            return rows;
        }
        Found = words.Length == 0 ? "" : found.Count == 0 ? _words["None"] : _words.Fill("Found", found.Count);
        if (words.Length == 0 && _isFirst)
        {
            rows.Add(new ThanksRow(_words["Thanks"]));
        }
        foreach (var group in Groups)
        {
            var works = found.Where(work => work.Group == group).ToList();
            if (works.Count == 0)
            {
                continue;
            }
            // The list of what one work is made of has one group, whose name says nothing more.
            if (_isFirst)
            {
                rows.Add(new HeadingRow($"{_words[$"Group_{group}"]} ({works.Count})"));
            }
            // The large works stand in the order the product names them in, the others by their names.
            rows.AddRange(works.OrderBy(work => group == "foundation" ? "" : work.Name, StringComparer.OrdinalIgnoreCase).Select(work => Row(work, words)));
        }
        if (found.Count == 0)
        {
            rows.Add(new NothingRow(_words["None"]));
        }
        return rows;
    }

    private static bool Has(Work work, string word) =>
        In(work.Name, word) || In(work.Licence, word) || In(work.Purpose, word) || In(work.About, word)
        || work.Holders.Any(holder => In(holder, word));

    private static bool In(string text, string word) => CultureInfo.InvariantCulture.CompareInfo.IndexOf(
        text, word, CompareOptions.IgnoreCase | CompareOptions.IgnoreNonSpace) >= 0;

    private LicenceRow Row(Work work, string[] searched)
    {
        var large = work.Group == "foundation";
        var detail = work.Purpose.Length > 0 ? work.Purpose : work.About;
        if (work.Products.Count > 0)
        {
            var where = _words.Fill("In", string.Join(", ", work.Products));
            detail = detail.Length == 0 ? where : $"{detail} ({where})";
        }
        // All of them are on the work's own page. The row has the first ones, or those that are searched for, and says
        // how many more there are.
        var few = large ? 2 : 1;
        var holders = string.Join("\n", work.Holders.OrderBy(holder => !searched.Any(word => In(holder, word))).Take(few)) + (work.Holders.Count > few ? $" (+{work.Holders.Count - few})" : "");
        var licence = _words.Licence(work.Licence);
        var spoken = string.Join(", ", new[] { work.Name, work.Version, detail, holders, licence }.Where(part => part.Length > 0));
        return large ? new FoundationRow(work, detail, holders, licence, spoken) : new SmallRow(work, detail, holders, licence, spoken);
    }
}

/// <summary>What the licence screen shows: a list of works, a work of it, what that is made of, and the way back. It
/// reads the lists when it is made and keeps nothing once it is let go of.</summary>
public sealed class LicencesModel
{
    private readonly IReadOnlyList<Work> _works;
    private readonly Func<string, LicenceFolder?>? _more;
    private readonly Stack<object> _behind = new();

    /// <param name="words">the words of the screen</param>
    /// <param name="folders">the folders that have the lists</param>
    /// <param name="more">where another list is that a work says it has (<see cref="Work.More"/>)</param>
    public LicencesModel(LicenceWords words, IReadOnlyList<LicenceFolder> folders, Func<string, LicenceFolder?>? more = null)
    {
        Words = words;
        _more = more;
        _works = LicenceList.Read(folders, words.Language);
        Shown = new WorksPage(words, words["Title"], _works.Where(work => work.Of.Length == 0).ToList(), true,
            _works.Count == 0 ? folders.Count > 0 ? folders[0].Path : LicenceList.FileName : "");
    }

    public LicenceWords Words { get; }

    /// <summary>A <see cref="WorksPage"/> or a <see cref="Work"/>.</summary>
    public object Shown { get; private set; }

    public void Open(Work work)
    {
        _behind.Push(Shown);
        Shown = work;
    }

    /// <summary>How many works <paramref name="work"/> names as its parts, or null when another list has them.</summary>
    public int? Parts(Work work) => HasMore(work) ? null : _works.Count(one => one.Of == work.Id);

    public bool HasMore(Work work) => work.More.Length > 0 && _more?.Invoke(work.More) is { } folder && LicenceList.IsIn(folder.Path);

    /// <summary>Opens the list of what <paramref name="work"/> is made of.</summary>
    public void OpenParts(Work work)
    {
        var parts = HasMore(work) && _more!(work.More) is { } folder
            ? LicenceList.Read(new[] { folder }, Words.Language)
            : _works.Where(one => one.Of == work.Id).ToList();
        _behind.Push(Shown);
        Shown = new WorksPage(Words, work.Name, parts, false);
    }

    /// <summary>Goes back to what was shown before, as it was left. False when there is nothing before it.</summary>
    public bool Back()
    {
        if (_behind.Count == 0)
        {
            return false;
        }
        Shown = _behind.Pop();
        return true;
    }
}
