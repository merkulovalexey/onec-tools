using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using System.Web.Script.Serialization;

namespace V8ToolUi;

/// <summary>Ошибка, текст которой понятен пользователю без подробностей.</summary>
public sealed class UserError : Exception
{
    public UserError(string message) : base(message) { }
}

/// <summary>Вызовы v8tool.exe. Все решения об обновлении принимает он, оболочка только показывает ответы.</summary>
public static class V8Tool
{
    static string Exe => Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "v8tool.exe");

    public sealed class BaseInfo { public string name = ""; public string description = ""; }
    sealed class BaseList { public List<BaseInfo> bases = new(); }
    public sealed class FileInfo { public int format; public string kind = ""; public string name = ""; public string? version; }
    public sealed class Change { public string change = ""; public string path = ""; }
    public sealed class Item
    {
        public string name = "";
        public string? old_version, new_version, installed;
        public List<Change> changes = new();
        public List<string> structural = new(), lost = new();
        public bool Same => installed != null && changes.Count == 0;
    }
    public sealed class Plan { public int format; public string @base = ""; public int code; public List<Item> items = new(); }

    /// <summary>Оболочка и v8tool выпускаются вместе; смешивать версии нельзя.</summary>
    public static async Task EnsureVersion()
    {
        if (!File.Exists(Exe)) throw new UserError("Рядом с программой нет v8tool.exe. Установите программу заново или распакуйте архив целиком.");
        var own = typeof(V8Tool).Assembly.GetName().Version.ToString(3);
        var its = (await Run(new[] { "--version" }, null, default)).Out.Trim();
        if (its != "v8tool " + own) throw new UserError($"Версии программ не совпадают: оболочка {own}, рядом лежит {its}. Установите программу заново или распакуйте архив целиком.");
    }

    public static async Task<List<BaseInfo>> Bases(Platform p, string server, CancellationToken stop)
    {
        var r = await Run(new[] { "bases", "--rac", p.Rac, "--agent", p.AgentOf(server), "--json" }, null, stop);
        return Read<BaseList>(r, 0).bases;
    }

    public static async Task<FileInfo> Info(string file, CancellationToken stop) =>
        Read<FileInfo>(await Run(new[] { "info", file, "--json" }, null, stop), 0);

    /// <summary>Проверенные настройки из файла: словари, массивы и простые значения.</summary>
    public static async Task<Dictionary<string, object>> Config(string path) =>
        Read<Dictionary<string, object>>(await Run(new[] { "config", "--config", path }, null, default), 0);

    /// <summary>Состояние последнего обновления базы с этой машины.</summary>
    public sealed class State
    {
        public string id = "", step = "", started = "", run_dir = "";
        public string? finished, error, backup;
        public int? code;
        public List<string> installed = new();
        public bool running, needs_human;
    }

    /// <summary>Как обновлять: выбор в окне подтверждения.</summary>
    public sealed class Way
    {
        public bool Dynamic, Approve;
        public int WarnMinutes;
        public string? CopyTo;
    }

    /// <summary>Проверенные файлы и план во временном каталоге: обновляется ровно то, что показано.</summary>
    public sealed class Checked
    {
        public string Dir = "";
        public List<string> Files = new(), Names = new();
        public Plan Plan = new();
    }

    /// <summary>Сравнивает файлы с базой. База не меняется.</summary>
    public static async Task<Checked> MakePlan(Settings s, IReadOnlyList<string> files, string work, CancellationToken stop)
    {
        var c = new Checked { Dir = work };
        foreach (var f in files)
        {
            c.Files.Add(f);
            c.Names.Add((await Info(f, stop)).name);
        }
        var config = WriteConfig(s, c.Names, work, null);
        var args = new[] { "plan", "--config", config, "--target", "base", "--json", "--out", Path.Combine(work, "plan.json") }.Concat(files);
        c.Plan = Read<Plan>(await Run(args, s.Password, stop), 0, 3, 4);
        return c;
    }

    /// <summary>План по готовому файлу настроек.</summary>
    public static async Task<Plan> PlanBy(string config, string target, IEnumerable<string> files, string password) =>
        Read<Plan>(await Run(new[] { "plan", "--config", config, "--target", target, "--json" }.Concat(files), password, default), 0, 3, 4);

    /// <summary>Обновляет базу выбранными расширениями и возвращает код v8tool. Идёт в отдельном процессе: закрытие окна его не прерывает.</summary>
    public static async Task<int> Deploy(Settings s, Checked c, IEnumerable<Item> items, Way way, Action<string> line)
    {
        var args = new List<string>
        {
            "deploy", "--config", WriteConfig(s, c.Names, c.Dir, way), "--target", "base", "--plan", Path.Combine(c.Dir, "plan.json"),
        };
        if (way.Dynamic) args.Add("--dynamic");
        if (way.Approve) args.Add("--approve-restructure");
        if (way.CopyTo == null) args.Add("--no-backup");
        args.AddRange(items.Select(i => c.Files[c.Names.IndexOf(i.name)]));
        return (await Run(args, s.Password, default, line)).Code;
    }

    /// <summary>null — обновлений этой базы ещё не было.</summary>
    public static async Task<State?> Status(Settings s, CancellationToken stop) =>
        await WithConfig(s, async at =>
        {
            var r = await Run(at.Concat(new[] { "--json" }), s.Password, stop);
            return r.Out.Trim() == "null" ? null : Read<State>(r, 0, 5);
        });

    /// <summary>Показывает журнал идущего обновления до конца.</summary>
    public static async Task<int> Follow(Settings s, Action<string> line) =>
        await WithConfig(s, async at => (await Run(at.Concat(new[] { "--follow" }), s.Password, default, line)).Code);

    /// <summary>Человек проверил базу: вернуть вход пользователям и разрешить новые обновления.</summary>
    public static async Task Resolve(Settings s) => await WithConfig(s, async at =>
    {
        var r = await Run(at.Concat(new[] { "--resolved" }), s.Password, default);
        if (r.Code != 0) throw new UserError(Clean(r.Err));
        return 0;
    });

    static async Task<T> WithConfig<T>(Settings s, Func<string[], Task<T>> work)
    {
        var dir = NewDir();
        try { return await work(new[] { "status", "--target", "base", "--config", WriteConfig(s, new[] { "-" }, dir, new Way()) }); }
        finally { Delete(dir); }
    }

    static string WriteConfig(Settings s, IReadOnlyList<string> names, string dir, Way? way)
    {
        var platform = Platform.At(s.Platform);
        var target = new Dictionary<string, object>
        {
            ["connection"] = new { server = s.Server, @base = s.Base },
            ["files"] = names,
        };
        if (s.User != "") target["user"] = s.User;
        if (way != null) target["sessions"] = new
        {
            agent = platform.AgentOf(s.Server), open = "terminate", warn_minutes = way.WarnMinutes, message = "Идёт обновление базы",
        };
        if (way?.CopyTo != null) target["backup"] = new { dt = way.CopyTo, always = true };
        var path = Path.Combine(dir, "v8tool.json"); // JSON — допустимый YAML
        File.WriteAllText(path, new JavaScriptSerializer().Serialize(new
        {
            platform = new { designer = platform.Designer, rac = platform.Rac },
            targets = new Dictionary<string, object> { ["base"] = target },
        }));
        return path;
    }

    public static string NewDir() =>
        Directory.CreateDirectory(Path.Combine(Path.GetTempPath(), "v8tool-ui-" + Guid.NewGuid().ToString("N"))).FullName;

    public static void Delete(string dir)
    {
        try { Directory.Delete(dir, true); }
        catch (IOException) { } // антивирус ещё держит файл; каталог временный
        catch (UnauthorizedAccessException) { }
    }

    static T Read<T>(Result r, params int[] good)
    {
        if (!good.Contains(r.Code)) throw new UserError(r.Err.Trim() == "" ? $"v8tool завершился с кодом {r.Code}" : Clean(r.Err));
        return new JavaScriptSerializer { MaxJsonLength = int.MaxValue }.Deserialize<T>(r.Out);
    }

    static string Clean(string error)
    {
        var s = error.Trim();
        return s.StartsWith("Ошибка: ") ? s.Substring("Ошибка: ".Length) : s;
    }

    struct Result { public int Code; public string Out, Err; }

    static async Task<Result> Run(IEnumerable<string> args, string? password, CancellationToken stop, Action<string>? line = null)
    {
        var info = new ProcessStartInfo(Exe, Join(args))
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            StandardOutputEncoding = Encoding.UTF8,
            StandardErrorEncoding = Encoding.UTF8,
        };
        // Переменные администратора машины не должны подменять выбранное в окне.
        foreach (var v in new[] { "V8TOOL_DESIGNER", "V8TOOL_RAC", "V8TOOL_IBCMD", "V8TOOL_PASSWORD" }) info.EnvironmentVariables.Remove(v);
        if (!string.IsNullOrEmpty(password)) info.EnvironmentVariables["V8TOOL_PASSWORD"] = password;
        using var p = Process.Start(info);
        using var _ = stop.Register(() => KillTree(p));
        var stdout = line == null ? p.StandardOutput.ReadToEndAsync() : Lines(p.StandardOutput, line);
        var stderr = line == null ? p.StandardError.ReadToEndAsync() : Lines(p.StandardError, line);
        await Task.WhenAll(stdout, stderr);
        await Task.Run(() => p.WaitForExit());
        stop.ThrowIfCancellationRequested();
        return new Result { Code = p.ExitCode, Out = stdout.Result, Err = stderr.Result };
    }

    static async Task<string> Lines(StreamReader from, Action<string> line)
    {
        while (await from.ReadLineAsync() is { } s) line(s);
        return "";
    }

    /// <summary>Вместе с v8tool останавливает запущенный им Конфигуратор. Только для команд, которые не меняют базу.</summary>
    public static void KillTree(Process p)
    {
        try
        {
            using var k = Process.Start(new ProcessStartInfo("taskkill", $"/T /F /PID {p.Id}") { UseShellExecute = false, CreateNoWindow = true });
            k.WaitForExit();
            if (!p.HasExited) p.Kill();
        }
        catch (InvalidOperationException) { } // уже завершился
    }

    public static string Join(IEnumerable<string> args) => string.Join(" ", args.Select(Quote));

    /// <summary>Правила разбора командной строки Windows: косые черты перед кавычкой удваиваются.</summary>
    static string Quote(string arg)
    {
        if (arg != "" && arg.All(c => c != '"' && !char.IsWhiteSpace(c))) return arg;
        var s = new StringBuilder("\"");
        var slashes = 0;
        foreach (var c in arg)
        {
            if (c == '\\') { slashes++; continue; }
            s.Append('\\', c == '"' ? slashes * 2 + 1 : slashes).Append(c);
            slashes = 0;
        }
        return s.Append('\\', slashes * 2).Append('"').ToString();
    }
}
