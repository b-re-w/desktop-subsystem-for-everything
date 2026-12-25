using System.Collections.ObjectModel;
using System.Text.Json;

namespace Dsx.Settings.Core;

/// <summary>What the window shows: every installed system of every kind, or the page of one.</summary>
public sealed class SettingsModel : Shown
{
    private readonly ITextSource _text;
    private readonly List<Source> _sources;
    private CancellationTokenSource? _following;

    private sealed class Source
    {
        public required Kind Kind { get; init; }
        public required ISubsystem Program { get; init; }
        public required UpdateRow Update { get; init; }
        public Report? Report { get; set; }
        public bool Running { get; set; }
        public string? Missing { get; set; }
    }

    public SettingsModel(ITextSource text, IEnumerable<(Kind Kind, ISubsystem Program)> programs)
    {
        _text = text;
        _sources = programs.Select(one => new Source
        {
            Kind = one.Kind,
            Program = one.Program,
            Update = new UpdateRow(one.Kind, one.Program, text),
        }).ToList();
        Updates = _sources.Select(source => source.Update).ToList();
    }

    public ObservableCollection<InstanceRow> Instances { get; } = new();

    /// <summary>The version of each kind, and its update.</summary>
    public IReadOnlyList<UpdateRow> Updates { get; }

    /// <summary>The system whose page is open, or null for the list.</summary>
    public InstanceRow? Open { get; private set; }

    public bool IsList => Open is null;
    public bool IsInstance => Open is not null;
    public string Title => Open?.Name ?? _text.Get("List_Title");

    /// <summary>Whether it is known that nothing is installed.</summary>
    public bool IsEmpty => Instances.Count == 0 && _sources.All(source => source.Report is not null);

    public bool IsUnreachable => _sources.Any(source => source.Report?.Unreachable == true);
    public string? Missing => _sources.Select(source => source.Missing).FirstOrDefault(why => why is not null);
    public bool IsMissing => Missing is not null;

    /// <summary>Why the last change was not made.</summary>
    public string? Error { get; private set; }

    public bool HasError
    {
        get => Error is not null;
        set
        {
            // The bar's close button.
            if (!value && Error is not null)
            {
                Error = null;
                Changed();
            }
        }
    }

    public void Show(InstanceRow instance)
    {
        Open = instance;
        Error = null;
        Changed();
    }

    public void Back()
    {
        Open = null;
        Error = null;
        Changed();
    }

    private void Fail(string why)
    {
        Error = why;
        Changed();
    }

    /// <summary>Follows every subsystem until <see cref="Rest"/>. One whose program ended, as it
    /// does when it is updated, is followed again by the next call: the window calls this when it
    /// is shown and each time it comes to the front.</summary>
    public void Follow()
    {
        _following ??= new CancellationTokenSource();
        foreach (var source in _sources.Where(source => !source.Running))
        {
            source.Running = true;
            _ = FollowAsync(source, _following);
        }
    }

    /// <summary>Follows nothing while nobody sees the window.</summary>
    public void Rest()
    {
        _following?.Cancel();
        _following = null;
        foreach (var source in _sources)
        {
            source.Running = false;
        }
    }

    private async Task FollowAsync(Source source, CancellationTokenSource following)
    {
        var why = await source.Program.FollowAsync(line =>
        {
            if (_following == following)
            {
                source.Missing = null;
                Tell(source, line);
            }
        }, following.Token);
        if (_following == following)
        {
            source.Running = false;
            if (source.Missing != why)
            {
                source.Missing = why;
                Changed();
            }
        }
    }

    private void Tell(Source source, string line)
    {
        try
        {
            source.Report = Report.Parse(line);
        }
        catch (JsonException)
        {
            // A line that is no report changes nothing of what is shown.
            return;
        }
        source.Update.Tell(source.Report);
        var all = _sources.SelectMany(one => (one.Report?.Instances ?? Array.Empty<Instance>())
            .Select(instance => (Source: one, Instance: instance))).ToList();
        // A kind's systems stand together, each kind by its own names.
        for (var i = Instances.Count - 1; i >= 0; i--)
        {
            if (!all.Any(one => Is(Instances[i], one.Source, one.Instance)))
            {
                if (Open == Instances[i])
                {
                    Open = null;
                }
                Instances.RemoveAt(i);
            }
        }
        for (var i = 0; i < all.Count; i++)
        {
            var (from, instance) = all[i];
            var row = Instances.FirstOrDefault(row => Is(row, from, instance));
            if (row is null)
            {
                Instances.Insert(i, new InstanceRow(from.Kind, from.Program, _text, Fail, instance));
                continue;
            }
            var at = Instances.IndexOf(row);
            if (at != i)
            {
                Instances.Move(at, i);
            }
            row.Value = instance;
        }
        Changed();
    }

    private static bool Is(InstanceRow row, Source source, Instance instance) =>
        row.Kind == source.Kind && row.Value.Id == instance.Id;
}
