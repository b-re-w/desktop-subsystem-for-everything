using System.IO;
using System.IO.Compression;
using System.Text;
using System.Text.Json;

namespace Dsx.Settings.Licences;

/// <summary>A folder that has a list of works (<c>licences.json</c>, which <c>licences/listing.py</c> describes), and
/// what it is the list of, for an app that shows several.</summary>
public sealed record LicenceFolder(string Path, string Product = "");

/// <summary>A text of a work's licence or notices. It stays on the disk until somebody reads it.</summary>
public sealed record WorkText(string Title, string File, long At, int Size)
{
    /// <summary>The whole text, as the work has it.</summary>
    public string Read()
    {
        using var file = System.IO.File.OpenRead(File);
        file.Seek(At, SeekOrigin.Begin);
        var packed = new byte[Size];
        for (var read = 0; read < Size;)
        {
            var more = file.Read(packed, read, Size - read);
            if (more == 0)
            {
                throw new EndOfStreamException($"{File} ends before the text of {Title} does");
            }
            read += more;
        }
        using var text = new StreamReader(new GZipStream(new MemoryStream(packed), CompressionMode.Decompress), Encoding.UTF8);
        return text.ReadToEnd().TrimEnd('\n');
    }
}

/// <summary>Something that others made and this product has in it.</summary>
public sealed class Work
{
    public string Id { get; init; } = "";
    public string Name { get; init; } = "";
    public string Version { get; init; } = "";

    /// <summary>"foundation", "part" or "library".</summary>
    public string Group { get; init; } = "library";

    /// <summary>The id of the work that it is a part of.</summary>
    public string Of { get; init; } = "";

    /// <summary>Its licence by name, with OR, AND and WITH as SPDX writes them.</summary>
    public string Licence { get; init; } = "";

    /// <summary>Whose it is, as its own licence or notice says.</summary>
    public IReadOnlyList<string> Holders { get; init; } = Array.Empty<string>();

    /// <summary>What it does in this product, in the app's language.</summary>
    public string Purpose { get; init; } = "";

    /// <summary>What it is in its makers' own words.</summary>
    public string About { get; init; } = "";

    public string Page { get; init; } = "";
    public string Source { get; init; } = "";
    public string People { get; init; } = "";

    /// <summary>Where this project's changes to it are, or nothing when it is as its makers made it.</summary>
    public string Changes { get; init; } = "";

    /// <summary>Where its whole source is, for a licence that asks for it.</summary>
    public string Offer { get; init; } = "";

    /// <summary>Another list that has what is inside it.</summary>
    public string More { get; init; } = "";

    public IReadOnlyList<WorkText> Texts { get; init; } = Array.Empty<WorkText>();

    /// <summary>The products whose lists have it.</summary>
    public List<string> Products { get; } = new();
}

/// <summary>Reads the lists of works that the packages come with.</summary>
public static class LicenceList
{
    public const string FileName = "licences.json";
    public const string TextsName = "licence-texts.gz";

    /// <summary>Whether a folder has a list.</summary>
    public static bool IsIn(string folder) => File.Exists(Path.Combine(folder, FileName));

    /// <summary>The works of every folder that has a list, each once, with the products it is in. A work whose
    /// source is offered elsewhere for each product stays apart for each.</summary>
    public static IReadOnlyList<Work> Read(IEnumerable<LicenceFolder> folders, string language)
    {
        var works = new List<Work>();
        var known = new Dictionary<string, Work>(StringComparer.Ordinal);
        foreach (var folder in folders.Where(folder => IsIn(folder.Path)))
        {
            foreach (var work in Read(folder.Path, language))
            {
                var key = string.Join("\n", work.Id, work.Version, work.Of, work.Offer, work.Changes);
                if (!known.TryGetValue(key, out var same))
                {
                    known[key] = same = work;
                    works.Add(work);
                }
                if (folder.Product.Length > 0 && !same.Products.Contains(folder.Product))
                {
                    same.Products.Add(folder.Product);
                }
            }
        }
        return works;
    }

    private static IEnumerable<Work> Read(string folder, string language)
    {
        using var file = File.OpenRead(Path.Combine(folder, FileName));
        using var list = JsonDocument.Parse(file);
        var texts = Path.Combine(folder, TextsName);
        var works = new List<Work>();
        foreach (var work in list.RootElement.GetProperty("works").EnumerateArray())
        {
            string Said(string field) => work.TryGetProperty(field, out var value) ? value.GetString() ?? "" : "";
            works.Add(new Work
            {
                Id = Said("id"),
                Name = Said("name"),
                Version = Said("version"),
                Group = Said("group"),
                Of = Said("of"),
                Licence = Said("licence_name"),
                Holders = work.TryGetProperty("holders", out var holders)
                    ? holders.EnumerateArray().Select(one => one.GetString() ?? "").ToArray() : Array.Empty<string>(),
                // Of the fourteen languages only the one that is shown is kept.
                Purpose = work.TryGetProperty("purpose", out var purpose)
                    && (purpose.TryGetProperty(language, out var told) || purpose.TryGetProperty("en", out told))
                    ? told.GetString() ?? "" : "",
                About = Said("about"),
                Page = Said("page"),
                Source = Said("source"),
                People = Said("people"),
                Changes = Said("changes"),
                Offer = Said("offer"),
                More = Said("more"),
                Texts = work.GetProperty("texts").EnumerateArray().Select(text => new WorkText(
                    text.GetProperty("title").GetString() ?? "", texts,
                    text.GetProperty("at").GetInt64(), text.GetProperty("size").GetInt32())).ToArray(),
            });
        }
        return works;
    }
}
