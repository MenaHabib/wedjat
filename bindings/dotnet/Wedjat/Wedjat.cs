// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// .NET wrapper for the Wedjat C API (wedjat.dll / libwedjat.so / libwedjat.dylib must be next
// to the application or on the library search path). Searches take the same options as the
// wedjat-cli program.

using System;
using System.Collections.Generic;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text.Json;

namespace Wedjat;

/// <summary>A matching line of a found file.</summary>
public sealed record FoundLine(long Number, string Text);

/// <summary>A found file or folder.</summary>
public sealed record FoundItem(
    string Path,
    string Name,
    string Folder,
    bool IsFolder,
    long Size,
    DateTimeOffset? Modified,
    long Hits,
    IReadOnlyList<FoundLine> Lines,
    string? Container);

/// <summary>Statistics of a finished search.</summary>
public sealed record SearchStats(long Found, long Hits, long Searched, long Errors, double Seconds, bool Cancelled);

/// <summary>Something that happened during a search.</summary>
public abstract record SearchEvent;
/// <summary>A result.</summary>
public sealed record FoundEvent(FoundItem Item) : SearchEvent;
/// <summary>A warning or error (for example an unreadable folder).</summary>
public sealed record MessageEvent(string Level, string? Path, string Text) : SearchEvent;
/// <summary>The search ended; always the last event.</summary>
public sealed record FinishedEvent(SearchStats Stats) : SearchEvent;

/// <summary>All results of a search run to the end.</summary>
public sealed record SearchResult(IReadOnlyList<FoundItem> Items, IReadOnlyList<MessageEvent> Messages, SearchStats Stats);

/// <summary>Raised when Wedjat rejects the options or cannot search.</summary>
public sealed class WedjatException(string message) : Exception(message);

/// <summary>Owns a search of the native library. The runtime keeps it alive while a call uses
/// it and releases it exactly once, even when it is never disposed.</summary>
internal sealed class SearchHandle : SafeHandle
{
    public SearchHandle() : base(IntPtr.Zero, ownsHandle: true) { }

    internal static SearchHandle From(IntPtr p)
    {
        var h = new SearchHandle();
        h.SetHandle(p);
        return h;
    }

    public override bool IsInvalid => handle == IntPtr.Zero;

    protected override bool ReleaseHandle()
    {
        Native.SearchFree(handle);
        return true;
    }
}

internal static class Native
{
    private const string Lib = "wedjat";

    [DllImport(Lib, EntryPoint = "wedjat_version")]
    internal static extern IntPtr Version();

    [DllImport(Lib, EntryPoint = "wedjat_search_start")]
    internal static extern IntPtr SearchStart(byte[] argsJson, out IntPtr error);

    [DllImport(Lib, EntryPoint = "wedjat_search_next")]
    internal static extern IntPtr SearchNext(SearchHandle search, uint timeoutMs);

    [DllImport(Lib, EntryPoint = "wedjat_search_cancel")]
    internal static extern void SearchCancel(SearchHandle search);

    [DllImport(Lib, EntryPoint = "wedjat_search_free")]
    internal static extern void SearchFree(IntPtr search);

    [DllImport(Lib, EntryPoint = "wedjat_search_run")]
    internal static extern IntPtr SearchRun(byte[] argsJson, out IntPtr error);

    [DllImport(Lib, EntryPoint = "wedjat_string_free")]
    internal static extern void StringFree(IntPtr s);

    internal static byte[] Utf8Z(string s)
    {
        var bytes = System.Text.Encoding.UTF8.GetBytes(s);
        Array.Resize(ref bytes, bytes.Length + 1);
        return bytes;
    }

    /// <summary>Reads and frees a string returned by the library.</summary>
    internal static string? Take(IntPtr p)
    {
        if (p == IntPtr.Zero) return null;
        try { return Marshal.PtrToStringUTF8(p); }
        finally { StringFree(p); }
    }
}

/// <summary>A running search. Dispose it when done.</summary>
public sealed class Search : IDisposable
{
    private readonly SearchHandle _handle;

    private Search(SearchHandle handle) => _handle = handle;

    /// <summary>The Wedjat library version.</summary>
    public static string LibraryVersion => Marshal.PtrToStringUTF8(Native.Version()) ?? "";

    /// <summary>Starts a search, e.g. <c>Search.Start("--text", "invoice AND paid", @"C:\Docs")</c>.</summary>
    public static Search Start(params string[] options)
    {
        var handle = Native.SearchStart(Native.Utf8Z(JsonSerializer.Serialize(options)), out var error);
        if (handle == IntPtr.Zero)
            throw new WedjatException(Native.Take(error) ?? "the search could not start");
        return new Search(SearchHandle.From(handle));
    }

    /// <summary>Runs a search to the end and returns all results.</summary>
    public static SearchResult Run(params string[] options)
    {
        var json = Native.Take(Native.SearchRun(Native.Utf8Z(JsonSerializer.Serialize(options)), out var error))
                   ?? throw new WedjatException(Native.Take(error) ?? "the search could not run");
        using var doc = JsonDocument.Parse(json);
        var root = doc.RootElement;
        var items = root.GetProperty("items").EnumerateArray().Select(ParseItem).ToList();
        var messages = root.GetProperty("messages").EnumerateArray().Select(ParseMessage).ToList();
        return new SearchResult(items, messages, ParseStats(root.GetProperty("stats")));
    }

    /// <summary>The events as they arrive; ends after the <see cref="FinishedEvent"/>.</summary>
    public IEnumerable<SearchEvent> Events()
    {
        while (true)
        {
            string? json;
            try
            {
                if (_handle.IsClosed) yield break;
                json = Native.Take(Native.SearchNext(_handle, 250));
            }
            catch (ObjectDisposedException)
            {
                yield break; // disposed by another thread
            }
            if (json is null) continue;
            var ev = ParseEvent(json);
            yield return ev;
            if (ev is FinishedEvent) yield break;
        }
    }

    /// <summary>Asks the search to stop; a <see cref="FinishedEvent"/> still follows.</summary>
    public void Cancel()
    {
        try
        {
            if (!_handle.IsClosed) Native.SearchCancel(_handle);
        }
        catch (ObjectDisposedException)
        {
            // Disposing it stopped the search.
        }
    }

    /// <inheritdoc />
    public void Dispose()
    {
        Cancel();
        _handle.Dispose();
    }

    private static SearchEvent ParseEvent(string json)
    {
        using var doc = JsonDocument.Parse(json);
        var root = doc.RootElement;
        return root.GetProperty("type").GetString() switch
        {
            "found" => new FoundEvent(ParseItem(root.GetProperty("item"))),
            "message" => ParseMessage(root.GetProperty("message")),
            _ => new FinishedEvent(ParseStats(root.GetProperty("stats"))),
        };
    }

    private static DateTimeOffset? Time(JsonElement e) =>
        e.ValueKind == JsonValueKind.Number
            ? DateTimeOffset.FromUnixTimeMilliseconds((long)(e.GetDouble() * 1000))
            : null;

    private static FoundItem ParseItem(JsonElement e) => new(
        e.GetProperty("path").GetString() ?? "",
        e.GetProperty("name").GetString() ?? "",
        e.GetProperty("folder").GetString() ?? "",
        e.GetProperty("is_folder").GetBoolean(),
        e.GetProperty("size").GetInt64(),
        Time(e.GetProperty("modified")),
        e.GetProperty("hits").GetInt64(),
        e.GetProperty("lines").EnumerateArray()
            .Select(l => new FoundLine(l.GetProperty("number").GetInt64(), l.GetProperty("text").GetString() ?? ""))
            .ToList(),
        e.GetProperty("container").ValueKind == JsonValueKind.String ? e.GetProperty("container").GetString() : null);

    private static MessageEvent ParseMessage(JsonElement e) => new(
        e.GetProperty("level").GetString() ?? "",
        e.GetProperty("path").ValueKind == JsonValueKind.String ? e.GetProperty("path").GetString() : null,
        e.GetProperty("text").GetString() ?? "");

    private static SearchStats ParseStats(JsonElement e) => new(
        e.GetProperty("found").GetInt64(),
        e.GetProperty("hits").GetInt64(),
        e.GetProperty("searched").GetInt64(),
        e.GetProperty("errors").GetInt64(),
        e.GetProperty("seconds").GetDouble(),
        e.GetProperty("cancelled").GetBoolean());
}
