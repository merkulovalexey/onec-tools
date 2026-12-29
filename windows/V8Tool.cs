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
        if (!File.Exists(Exe)) throw new UserError("Рядом с программой нет v8tool.exe. Распакуйте архив целиком.");
        var own = typeof(V8Tool).Assembly.GetName().Version.ToString(3);
        var its = (await Run(new[] { "--version" }, null, default)).Out.Trim();
        if (its != "v8tool " + own) throw new UserError($"Версии программ не совпадают: оболочка {own}, рядом лежит {its}. Распакуйте архив целиком.");
    }

    public static async Task<List<BaseInfo>> Bases(Platform p, string server, CancellationToken stop)
    {
        var r = await Run(new[] { "bases", "--rac", p.Rac, "--agent", p.AgentOf(server), "--json" }, null, stop);
        return Read<BaseList>(r, 0).bases;
    }

    public static async Task<FileInfo> Info(string file, CancellationToken stop) =>
        Read<FileInfo>(await Run(new[] { "info", file, "--json" }, null, stop), 0);

    /// <summary>Сравнивает файлы с базой. База не меняется.</summary>
    public static async Task<Plan> MakePlan(Settings s, IReadOnlyList<string> files, string work, CancellationToken stop)
    {
        var names = new List<string>();
        foreach (var f in files) names.Add((await Info(f, stop)).name);
        var config = Path.Combine(work, "v8tool.json"); // JSON — допустимый YAML
        File.WriteAllText(config, new JavaScriptSerializer().Serialize(new
        {
            platform = new { designer = Path.Combine(s.Platform, "1cv8.exe") },
            targets = new Dictionary<string, object>
            {
                ["base"] = new
                {
                    connection = new { server = s.Server, @base = s.Base },
                    user = s.User == "" ? null : s.User,
                    files = names,
                },
            },
        }));
        var args = new[] { "plan", "--config", config, "--target", "base", "--json" }.Concat(files);
        return Read<Plan>(await Run(args, s.Password, stop), 0, 3, 4);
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

    static async Task<Result> Run(IEnumerable<string> args, string? password, CancellationToken stop)
    {
        var info = new ProcessStartInfo(Exe, string.Join(" ", args.Select(Quote)))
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
        var stdout = p.StandardOutput.ReadToEndAsync();
        var stderr = p.StandardError.ReadToEndAsync();
        await Task.WhenAll(stdout, stderr);
        await Task.Run(() => p.WaitForExit());
        stop.ThrowIfCancellationRequested();
        return new Result { Code = p.ExitCode, Out = stdout.Result, Err = stderr.Result };
    }

    /// <summary>Вместе с v8tool останавливает запущенный им Конфигуратор. Только для команд, которые не меняют базу.</summary>
    static void KillTree(Process p)
    {
        try
        {
            using var k = Process.Start(new ProcessStartInfo("taskkill", $"/T /F /PID {p.Id}") { UseShellExecute = false, CreateNoWindow = true });
            k.WaitForExit();
            if (!p.HasExited) p.Kill();
        }
        catch (InvalidOperationException) { } // уже завершился
    }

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
