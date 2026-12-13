// Copyright 2026 RunCat365 contributors
//
//    Licensed under the Apache License, Version 2.0 (the "License");
//    you may not use this file except in compliance with the License.
//    You may obtain a copy of the License at
//
//        http://www.apache.org/licenses/LICENSE-2.0
//
//    Unless required by applicable law or agreed to in writing, software
//    distributed under the License is distributed on an "AS IS" BASIS,
//    WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
//    See the License for the specific language governing permissions and
//    limitations under the License.

using System.Globalization;
using System.Text;
using System.Text.RegularExpressions;

namespace RunCat365
{
    internal enum FileSearchSortColumn
    {
        Name,
        Path,
        Size,
        DateModified,
    }

    internal enum FileSearchFilter
    {
        All,
        Audio,
        Compressed,
        Document,
        Executable,
        Folder,
        Picture,
        Video,
    }

    internal static class FileSearchFilterExtension
    {
        internal static string? GetQuery(this FileSearchFilter filter)
        {
            return filter switch
            {
                FileSearchFilter.Audio => "ext:aac;ac3;aif;aifc;aiff;amr;ape;au;cda;dts;fla;flac;it;m1a;m2a;m3u;m4a;m4b;m4p;mid;midi;mka;mod;mp2;mp3;mpa;ogg;opus;ra;rmi;spc;snd;umx;voc;wav;weba;wma;xm",
                FileSearchFilter.Compressed => "ext:7z;ace;arj;bz2;cab;gz;gzip;jar;r00;r01;r02;r03;r04;r05;r06;r07;r08;r09;r10;r11;r12;r13;r14;r15;r16;r17;r18;r19;r20;r21;r22;r23;r24;r25;r26;r27;r28;r29;rar;tar;tgz;txz;xz;z;zip;zst",
                FileSearchFilter.Document => "ext:c;chm;cpp;csv;cxx;doc;docm;docx;dot;dotm;dotx;h;hpp;htm;html;hxx;ini;java;js;json;lua;md;mht;mhtml;odp;ods;odt;pdf;potx;potm;ppam;ppsm;ppsx;pps;ppt;pptm;pptx;py;rtf;sldm;sldx;thmx;txt;vsd;wpd;wps;wri;xlam;xls;xlsb;xlsm;xlsx;xltm;xltx;xml;yaml;yml",
                FileSearchFilter.Executable => "ext:bat;cmd;exe;msi;msp;ps1;scr;com;lnk",
                FileSearchFilter.Folder => "folder:",
                FileSearchFilter.Picture => "ext:ani;avif;bmp;gif;heic;heif;ico;jfif;jpe;jpeg;jpg;pcx;png;psd;svg;tga;tif;tiff;webp;wmf",
                FileSearchFilter.Video => "ext:3g2;3gp;3gp2;3gpp;amv;asf;avi;bik;divx;flv;m1v;m2t;m2ts;m2v;m4v;mkv;mov;mp2v;mp4;mpe;mpeg;mpg;mpv2;mts;ogm;ogv;qt;rm;rmvb;ts;vob;webm;wmv",
                _ => null,
            };
        }
    }

    internal sealed class FileSearchOptions
    {
        public bool MatchCase { get; set; }
        public bool MatchWholeWord { get; set; }
        public bool MatchPath { get; set; }
        public bool EnableRegex { get; set; }
    }

    internal sealed class FileSearchCandidate(FileIndex index)
    {
        private readonly Dictionary<long, string> directoryPathCache = new(1024);
        private string? fullPath;
        private bool fullPathResolved;

        internal FileIndex Index { get; } = index;

        internal int EntryIndex { get; private set; }

        internal string Name { get; private set; } = "";

        internal void Reset(int entryIndex)
        {
            EntryIndex = entryIndex;
            Name = Index.GetName(entryIndex);
            fullPath = null;
            fullPathResolved = false;
        }

        internal string? FullPath
        {
            get
            {
                if (!fullPathResolved)
                {
                    fullPath = Index.GetFullPath(EntryIndex, directoryPathCache);
                    fullPathResolved = true;
                }
                return fullPath;
            }
        }

        internal bool EnsureMetadata()
        {
            if (Index.HasMetadata(EntryIndex)) return true;
            var path = FullPath;
            if (path is null) return false;
            return FileSearchEngine.LoadMetadata(Index, EntryIndex, path);
        }
    }

    internal abstract class SearchCondition
    {
        internal bool Negated { get; set; }

        internal virtual bool RequiresMetadata => false;

        internal bool Evaluate(FileSearchCandidate candidate) => Matches(candidate) != Negated;

        protected abstract bool Matches(FileSearchCandidate candidate);
    }

    internal sealed class TextCondition(string text, bool matchCase, bool matchWholeWord, bool matchPath) : SearchCondition
    {
        private readonly StringComparison comparison = matchCase ? StringComparison.Ordinal : StringComparison.OrdinalIgnoreCase;

        protected override bool Matches(FileSearchCandidate candidate)
        {
            var target = matchPath ? candidate.FullPath : candidate.Name;
            if (target is null) return false;
            if (!matchWholeWord) return target.Contains(text, comparison);
            var start = 0;
            while (start <= target.Length - text.Length)
            {
                var found = target.IndexOf(text, start, comparison);
                if (found < 0) return false;
                var end = found + text.Length;
                var startsWord = found == 0 || !char.IsLetterOrDigit(target[found - 1]);
                var endsWord = end == target.Length || !char.IsLetterOrDigit(target[end]);
                if (startsWord && endsWord) return true;
                start = found + 1;
            }
            return false;
        }
    }

    internal sealed class RegexCondition(Regex regex, bool matchPath) : SearchCondition
    {
        protected override bool Matches(FileSearchCandidate candidate)
        {
            var target = matchPath ? candidate.FullPath : candidate.Name;
            return target is not null && regex.IsMatch(target);
        }
    }

    internal sealed class WildcardCondition(string pattern, bool matchCase, bool matchPath) : SearchCondition
    {
        private readonly string literalSuffix = GetLiteralSuffix(pattern);

        private static string GetLiteralSuffix(string pattern)
        {
            var lastWildcard = pattern.LastIndexOfAny(['*', '?']);
            return pattern[(lastWildcard + 1)..];
        }

        protected override bool Matches(FileSearchCandidate candidate)
        {
            var target = matchPath ? candidate.FullPath : candidate.Name;
            if (target is null) return false;
            var comparison = matchCase ? StringComparison.Ordinal : StringComparison.OrdinalIgnoreCase;
            if (literalSuffix.Length > 0 && !target.EndsWith(literalSuffix, comparison)) return false;
            return IsMatch(target, pattern, matchCase);
        }

        internal static bool IsMatch(ReadOnlySpan<char> text, ReadOnlySpan<char> pattern, bool matchCase)
        {
            int textPosition = 0, patternPosition = 0, starPosition = -1, resumePosition = 0;
            while (textPosition < text.Length)
            {
                if (patternPosition < pattern.Length && pattern[patternPosition] == '*')
                {
                    starPosition = patternPosition++;
                    resumePosition = textPosition;
                }
                else if (patternPosition < pattern.Length && (pattern[patternPosition] == '?' || CharactersEqual(pattern[patternPosition], text[textPosition], matchCase)))
                {
                    patternPosition++;
                    textPosition++;
                }
                else if (starPosition >= 0)
                {
                    patternPosition = starPosition + 1;
                    textPosition = ++resumePosition;
                }
                else
                {
                    return false;
                }
            }
            while (patternPosition < pattern.Length && pattern[patternPosition] == '*') patternPosition++;
            return patternPosition == pattern.Length;
        }

        private static bool CharactersEqual(char left, char right, bool matchCase)
        {
            if (left == right) return true;
            return !matchCase && char.ToUpperInvariant(left) == char.ToUpperInvariant(right);
        }
    }

    internal sealed class ExtensionCondition(HashSet<string> extensions) : SearchCondition
    {
        protected override bool Matches(FileSearchCandidate candidate)
        {
            if (candidate.Index.IsDirectory(candidate.EntryIndex)) return false;
            var name = candidate.Name;
            var dot = name.LastIndexOf('.');
            if (dot < 0) return extensions.Contains("");
            return extensions.GetAlternateLookup<ReadOnlySpan<char>>().Contains(name.AsSpan(dot + 1));
        }
    }

    internal sealed class KindCondition(bool directory) : SearchCondition
    {
        protected override bool Matches(FileSearchCandidate candidate)
        {
            return candidate.Index.IsDirectory(candidate.EntryIndex) == directory;
        }
    }

    internal sealed class SizeCondition(string comparison, long value) : SearchCondition
    {
        internal override bool RequiresMetadata => true;

        protected override bool Matches(FileSearchCandidate candidate)
        {
            if (candidate.Index.IsDirectory(candidate.EntryIndex)) return false;
            if (!candidate.EnsureMetadata()) return false;
            var size = candidate.Index.GetSize(candidate.EntryIndex);
            return FileSearchEngine.Compare(size, value, comparison);
        }
    }

    internal sealed class DateCondition(string comparison, DateTime start, DateTime end) : SearchCondition
    {
        internal override bool RequiresMetadata => true;

        protected override bool Matches(FileSearchCandidate candidate)
        {
            if (!candidate.EnsureMetadata()) return false;
            var modified = candidate.Index.GetModified(candidate.EntryIndex);
            if (modified is null) return false;
            var value = modified.Value;
            return comparison switch
            {
                ">" => value >= end,
                ">=" => value >= start,
                "<" => value < start,
                "<=" => value < end,
                _ => value >= start && value < end,
            };
        }
    }

    internal sealed class FileSearchQuery
    {
        internal List<List<SearchCondition>> Clauses { get; } = [];

        internal bool IsEmpty => Clauses.Count == 0;

        internal bool Evaluate(FileSearchCandidate candidate)
        {
            foreach (var clause in Clauses)
            {
                var any = false;
                foreach (var condition in clause)
                {
                    if (condition.Evaluate(candidate))
                    {
                        any = true;
                        break;
                    }
                }
                if (!any) return false;
            }
            return true;
        }

        internal static FileSearchQuery Parse(string text, FileSearchOptions options, FileSearchFilter filter)
        {
            var query = new FileSearchQuery();
            if (options.EnableRegex)
            {
                if (!string.IsNullOrWhiteSpace(text))
                {
                    var regexOptions = RegexOptions.CultureInvariant | RegexOptions.Compiled | (options.MatchCase ? RegexOptions.None : RegexOptions.IgnoreCase);
                    query.Clauses.Add([new RegexCondition(new Regex(text, regexOptions), options.MatchPath)]);
                }
            }
            else
            {
                query.AddTokens(Tokenize(text), options);
            }
            var filterQuery = filter.GetQuery();
            if (filterQuery is not null) query.AddTokens(Tokenize(filterQuery), options);
            query.Clauses.Sort((left, right) => Cost(left).CompareTo(Cost(right)));
            return query;
        }

        private static int Cost(List<SearchCondition> clause)
        {
            return clause.Any(c => c.RequiresMetadata) ? 1 : 0;
        }

        private void AddTokens(List<string> tokens, FileSearchOptions options)
        {
            var joinWithPrevious = false;
            foreach (var token in tokens)
            {
                if (token == "|")
                {
                    joinWithPrevious = Clauses.Count > 0;
                    continue;
                }
                var alternatives = SplitOutsideQuotes(token, '|');
                var conditions = alternatives
                    .Where(a => a.Length > 0)
                    .Select(a => ParseCondition(a, options))
                    .Where(c => c is not null)
                    .Select(c => c!)
                    .ToList();
                if (conditions.Count == 0) continue;
                if (joinWithPrevious && Clauses.Count > 0)
                {
                    Clauses[^1].AddRange(conditions);
                }
                else
                {
                    Clauses.Add(conditions);
                }
                joinWithPrevious = token.EndsWith('|');
            }
        }

        private static SearchCondition? ParseCondition(string token, FileSearchOptions options)
        {
            var negated = false;
            while (token.StartsWith('!'))
            {
                negated = !negated;
                token = token[1..];
            }
            if (token.Length == 0) return null;
            var condition = ParsePositiveCondition(token, options);
            if (condition is not null) condition.Negated = negated;
            return condition;
        }

        private static SearchCondition? ParsePositiveCondition(string token, FileSearchOptions options)
        {
            var colon = token.IndexOf(':');
            if (colon > 0 && !token.StartsWith('"'))
            {
                var function = token[..colon].ToLowerInvariant();
                var argument = Unquote(token[(colon + 1)..]);
                switch (function)
                {
                    case "ext":
                        var extensions = argument.Split(';', StringSplitOptions.TrimEntries)
                            .Select(e => e.TrimStart('.'))
                            .ToHashSet(StringComparer.OrdinalIgnoreCase);
                        return new ExtensionCondition(extensions);
                    case "file":
                    case "files":
                        return WithOptionalText(new KindCondition(false), argument, options);
                    case "folder":
                    case "folders":
                        return WithOptionalText(new KindCondition(true), argument, options);
                    case "regex":
                        var regexOptions = RegexOptions.CultureInvariant | RegexOptions.Compiled | (options.MatchCase ? RegexOptions.None : RegexOptions.IgnoreCase);
                        return new RegexCondition(new Regex(argument, regexOptions), options.MatchPath || argument.Contains(@"\\"));
                    case "path":
                        return CreateTextCondition(argument, options, true, options.MatchCase);
                    case "case":
                        return CreateTextCondition(argument, options, options.MatchPath || argument.Contains('\\'), true);
                    case "nocase":
                        return CreateTextCondition(argument, options, options.MatchPath || argument.Contains('\\'), false);
                    case "size":
                        return ParseSizeCondition(argument);
                    case "dm":
                    case "datemodified":
                        return ParseDateCondition(argument);
                }
                if (function.Length == 1 && char.IsLetter(function[0]))
                {
                    return CreateTextCondition(Unquote(token), options, true, options.MatchCase);
                }
            }
            var text = Unquote(token);
            return CreateTextCondition(text, options, options.MatchPath || text.Contains('\\'), options.MatchCase);
        }

        private static SearchCondition? WithOptionalText(KindCondition kind, string argument, FileSearchOptions options)
        {
            if (argument.Length == 0) return kind;
            var text = CreateTextCondition(argument, options, options.MatchPath || argument.Contains('\\'), options.MatchCase);
            return text is null ? kind : new AllCondition([kind, text]);
        }

        private static SearchCondition? CreateTextCondition(string text, FileSearchOptions options, bool matchPath, bool matchCase)
        {
            if (text.Length == 0) return null;
            if (text.Contains('*') || text.Contains('?'))
            {
                return new WildcardCondition(text, matchCase, matchPath);
            }
            return new TextCondition(text, matchCase, options.MatchWholeWord, matchPath);
        }

        private static (string Comparison, string Value) SplitComparison(string argument)
        {
            foreach (var op in new[] { ">=", "<=", ">", "<", "=" })
            {
                if (argument.StartsWith(op)) return (op, argument[op.Length..].Trim());
            }
            return ("=", argument.Trim());
        }

        private static SearchCondition? ParseSizeCondition(string argument)
        {
            var (comparison, value) = SplitComparison(argument);
            var bytes = value.ToLowerInvariant() switch
            {
                "empty" => 0L,
                "tiny" => 10L * 1024,
                "small" => 100L * 1024,
                "medium" => 1024L * 1024,
                "large" => 16L * 1024 * 1024,
                "huge" => 128L * 1024 * 1024,
                "gigantic" => 1024L * 1024 * 1024,
                _ => ParseByteSize(value),
            };
            if (bytes is null) return null;
            if (comparison == "=" && value.Any(char.IsLetter) && value.ToLowerInvariant() is "tiny" or "small" or "medium" or "large" or "huge" or "gigantic")
            {
                comparison = value.ToLowerInvariant() is "tiny" or "small" or "medium" ? "<=" : ">";
            }
            return new SizeCondition(comparison, bytes.Value);
        }

        private static long? ParseByteSize(string value)
        {
            var match = Regex.Match(value, @"^\s*(\d+(?:\.\d+)?)\s*(b|kb|k|mb|m|gb|g|tb|t)?\s*$", RegexOptions.IgnoreCase);
            if (!match.Success) return null;
            var number = double.Parse(match.Groups[1].Value, CultureInfo.InvariantCulture);
            var multiplier = match.Groups[2].Value.ToLowerInvariant() switch
            {
                "kb" or "k" => 1024d,
                "mb" or "m" => 1024d * 1024,
                "gb" or "g" => 1024d * 1024 * 1024,
                "tb" or "t" => 1024d * 1024 * 1024 * 1024,
                _ => 1d,
            };
            return (long)(number * multiplier);
        }

        private static SearchCondition? ParseDateCondition(string argument)
        {
            var (comparison, value) = SplitComparison(argument);
            var today = DateTime.Today;
            var weekStart = today.AddDays(-(((int)today.DayOfWeek - (int)CultureInfo.CurrentCulture.DateTimeFormat.FirstDayOfWeek + 7) % 7));
            (DateTime Start, DateTime End)? range = value.ToLowerInvariant() switch
            {
                "today" => (today, today.AddDays(1)),
                "yesterday" => (today.AddDays(-1), today),
                "thisweek" => (weekStart, weekStart.AddDays(7)),
                "lastweek" => (weekStart.AddDays(-7), weekStart),
                "thismonth" => (new DateTime(today.Year, today.Month, 1), new DateTime(today.Year, today.Month, 1).AddMonths(1)),
                "lastmonth" => (new DateTime(today.Year, today.Month, 1).AddMonths(-1), new DateTime(today.Year, today.Month, 1)),
                "thisyear" => (new DateTime(today.Year, 1, 1), new DateTime(today.Year + 1, 1, 1)),
                "lastyear" => (new DateTime(today.Year - 1, 1, 1), new DateTime(today.Year, 1, 1)),
                _ => ParseDateRange(value),
            };
            if (range is null) return null;
            return new DateCondition(comparison, range.Value.Start, range.Value.End);
        }

        private static (DateTime Start, DateTime End)? ParseDateRange(string value)
        {
            if (Regex.IsMatch(value, @"^\d{4}$") && int.TryParse(value, out var year))
            {
                return (new DateTime(year, 1, 1), new DateTime(year + 1, 1, 1));
            }
            if (DateTime.TryParseExact(value, ["yyyy-MM", "yyyy/MM"], CultureInfo.InvariantCulture, DateTimeStyles.None, out var month))
            {
                return (month, month.AddMonths(1));
            }
            if (DateTime.TryParse(value, CultureInfo.CurrentCulture, DateTimeStyles.None, out var day)
                || DateTime.TryParse(value, CultureInfo.InvariantCulture, DateTimeStyles.None, out day))
            {
                return (day.Date, day.Date.AddDays(1));
            }
            return null;
        }

        private static string Unquote(string text)
        {
            return text.Replace("\"", "");
        }

        private static List<string> SplitOutsideQuotes(string text, char separator)
        {
            var parts = new List<string>();
            var builder = new StringBuilder();
            var inQuotes = false;
            foreach (var character in text)
            {
                if (character == '"') inQuotes = !inQuotes;
                if (character == separator && !inQuotes)
                {
                    parts.Add(builder.ToString());
                    builder.Clear();
                    continue;
                }
                builder.Append(character);
            }
            parts.Add(builder.ToString());
            return parts;
        }

        internal static List<string> Tokenize(string text)
        {
            var tokens = new List<string>();
            var builder = new StringBuilder();
            var inQuotes = false;
            foreach (var character in text)
            {
                if (character == '"') inQuotes = !inQuotes;
                if (char.IsWhiteSpace(character) && !inQuotes)
                {
                    if (builder.Length > 0) tokens.Add(builder.ToString());
                    builder.Clear();
                    continue;
                }
                builder.Append(character);
            }
            if (builder.Length > 0) tokens.Add(builder.ToString());
            return tokens;
        }
    }

    internal sealed class AllCondition(List<SearchCondition> conditions) : SearchCondition
    {
        internal override bool RequiresMetadata => conditions.Any(c => c.RequiresMetadata);

        protected override bool Matches(FileSearchCandidate candidate)
        {
            foreach (var condition in conditions)
            {
                if (!condition.Evaluate(candidate)) return false;
            }
            return true;
        }
    }

    internal static class FileSearchEngine
    {
        private const int CHUNK_SIZE = 16384;
        private const int EXPLICIT_NAME_SORT_LIMIT = 200000;

        internal static bool Compare(long left, long right, string comparison)
        {
            return comparison switch
            {
                ">" => left > right,
                ">=" => left >= right,
                "<" => left < right,
                "<=" => left <= right,
                _ => left == right,
            };
        }

        internal static bool LoadMetadata(FileIndex index, int entryIndex, string path)
        {
            try
            {
                var information = new FileInfo(path);
                if (index.IsDirectory(entryIndex))
                {
                    var directory = new DirectoryInfo(path);
                    if (!directory.Exists) return false;
                    index.SetMetadata(entryIndex, -1, directory.LastWriteTimeUtc);
                    return true;
                }
                if (!information.Exists) return false;
                index.SetMetadata(entryIndex, information.Length, information.LastWriteTimeUtc);
                return true;
            }
            catch
            {
                return false;
            }
        }

        internal static int[] Search(
            FileIndex index,
            FileSearchQuery query,
            FileSearchSortColumn sortColumn,
            bool ascending,
            CancellationToken cancellationToken
        )
        {
            index.Lock.EnterReadLock();
            try
            {
                var order = index.GetNameOrder();
                var chunkCount = (order.Length + CHUNK_SIZE - 1) / CHUNK_SIZE;
                var chunkResults = new List<int>[chunkCount];
                var parallelOptions = new ParallelOptions { CancellationToken = cancellationToken };
                Parallel.For(0, chunkCount, parallelOptions, () => new FileSearchCandidate(index), (chunk, state, candidate) =>
                {
                    if (cancellationToken.IsCancellationRequested)
                    {
                        state.Stop();
                        return candidate;
                    }
                    var start = chunk * CHUNK_SIZE;
                    var end = Math.Min(order.Length, start + CHUNK_SIZE);
                    var results = new List<int>();
                    for (int i = start; i < end; i++)
                    {
                        var entryIndex = order[i];
                        if (index.IsDeleted(entryIndex)) continue;
                        if (query.IsEmpty)
                        {
                            results.Add(entryIndex);
                            continue;
                        }
                        candidate.Reset(entryIndex);
                        if (query.Evaluate(candidate)) results.Add(entryIndex);
                    }
                    chunkResults[chunk] = results;
                    return candidate;
                }, _ => { });
                cancellationToken.ThrowIfCancellationRequested();

                var total = chunkResults.Sum(r => r?.Count ?? 0);
                var combined = new int[total];
                var offset = 0;
                foreach (var results in chunkResults)
                {
                    if (results is null) continue;
                    results.CopyTo(combined, offset);
                    offset += results.Count;
                }
                Sort(index, combined, sortColumn, ascending, cancellationToken);
                return combined;
            }
            finally
            {
                index.Lock.ExitReadLock();
            }
        }

        private static void Sort(FileIndex index, int[] results, FileSearchSortColumn sortColumn, bool ascending, CancellationToken cancellationToken)
        {
            switch (sortColumn)
            {
                case FileSearchSortColumn.Name:
                    if (results.Length <= EXPLICIT_NAME_SORT_LIMIT) Array.Sort(results, index.CompareByName);
                    break;
                case FileSearchSortColumn.Path:
                    var paths = new string[results.Length];
                    Parallel.For(0, results.Length, new ParallelOptions { CancellationToken = cancellationToken }, () => new Dictionary<long, string>(), (i, state, cache) =>
                    {
                        paths[i] = index.GetDirectoryPath(results[i], cache) ?? "";
                        return cache;
                    }, _ => { });
                    var keys = paths.Select((p, i) => (p, i)).ToArray();
                    Array.Sort(keys, (left, right) =>
                    {
                        var result = string.Compare(left.p, right.p, StringComparison.OrdinalIgnoreCase);
                        return result != 0 ? result : index.CompareByName(results[left.i], results[right.i]);
                    });
                    var sorted = keys.Select(k => results[k.i]).ToArray();
                    sorted.CopyTo(results, 0);
                    break;
                case FileSearchSortColumn.Size:
                case FileSearchSortColumn.DateModified:
                    Parallel.For(0, results.Length, new ParallelOptions { CancellationToken = cancellationToken }, () => new Dictionary<long, string>(), (i, state, cache) =>
                    {
                        var entryIndex = results[i];
                        if (!index.HasMetadata(entryIndex))
                        {
                            var path = index.GetFullPath(entryIndex, cache);
                            if (path is not null) LoadMetadata(index, entryIndex, path);
                        }
                        return cache;
                    }, _ => { });
                    if (sortColumn == FileSearchSortColumn.Size)
                    {
                        Array.Sort(results, (left, right) =>
                        {
                            var result = index.GetSize(left).CompareTo(index.GetSize(right));
                            return result != 0 ? result : index.CompareByName(left, right);
                        });
                    }
                    else
                    {
                        Array.Sort(results, (left, right) =>
                        {
                            var result = Nullable.Compare(index.GetModified(left), index.GetModified(right));
                            return result != 0 ? result : index.CompareByName(left, right);
                        });
                    }
                    break;
            }
            if (!ascending) Array.Reverse(results);
        }
    }
}
