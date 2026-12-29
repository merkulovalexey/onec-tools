using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Net;
using System.Security.Cryptography;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using System.Web.Script.Serialization;

namespace V8ToolUi;

/// <summary>Обновление самой программы из релизов GitHub.</summary>
/// <remarks>Работающую программу заменить нельзя, поэтому установщик запускает её копия из временного каталога.
/// Она же открывает новую версию: от имени пользователя, а не администратора, под которым работал установщик.</remarks>
static class Updater
{
    const string Repository = "merkulovalexey/onec-tools";
#if TEST_UPDATES
    static readonly Uri Api = new("http://localhost:8099/");
#else
    static readonly Uri Api = new("https://api.github.com/");
#endif

    public static Version Current
    {
        get { var v = typeof(Updater).Assembly.GetName().Version; return new Version(v.Major, v.Minor, v.Build); }
    }

    public static string PageOf(Version v) => $"https://github.com/{Repository}/releases/tag/v{v}";

    public sealed class Setup
    {
        public Version Version = new();
        public Uri Url = Api;
        public string Sha256 = "";
    }

    sealed class Asset { public string name = "", browser_download_url = ""; public string? digest = null; }
    sealed class Release { public string tag_name = ""; public List<Asset> assets = new(); }

    /// <summary>Версия новее установленной или null.</summary>
    public static async Task<Setup?> Find(CancellationToken stop)
    {
        using var body = new MemoryStream();
        await Get(new Uri(Api, $"repos/{Repository}/releases/latest"), body, null, stop);
        var r = new JavaScriptSerializer { MaxJsonLength = int.MaxValue }.Deserialize<Release>(Encoding.UTF8.GetString(body.ToArray()));
        if (!Version.TryParse(r.tag_name.TrimStart('v'), out var v) || v <= Current) return null;
        var setup = r.assets.FirstOrDefault(a => a.name == $"v8tool-{v}-windows-x86_64-setup.exe");
        const string sha = "sha256:";
        if (setup?.digest?.StartsWith(sha) != true)
            throw new UserError($"Вышла версия {v}, но установщика или его контрольной суммы в релизе нет. Скачайте её вручную: {PageOf(v)}");
        return new Setup { Version = v, Url = new Uri(setup.browser_download_url), Sha256 = setup.digest.Substring(sha.Length) };
    }

    /// <summary>Скачивает установщик и передаёт его копии программы. После этого окно нужно закрыть.</summary>
    public static async Task Start(Setup s, IProgress<int> percent, CancellationToken stop)
    {
        var dir = V8Tool.NewDir();
        try
        {
            var setup = Path.Combine(dir, "setup.exe");
            using (var f = File.Create(setup)) await Get(s.Url, f, percent, stop);
            using (var f = File.OpenRead(setup)) Verify(f, s.Sha256);
            var own = typeof(Updater).Assembly.Location;
            var copy = Path.Combine(dir, Path.GetFileName(own));
            File.Copy(own, copy);
            if (File.Exists(own + ".config")) File.Copy(own + ".config", copy + ".config");
            using var me = Process.GetCurrentProcess();
            using var _ = Process.Start(new ProcessStartInfo(copy, V8Tool.Join(new[] { "--install", me.Id.ToString(), setup, s.Sha256, own })) { UseShellExecute = false });
        }
        catch
        {
            V8Tool.Delete(dir);
            throw;
        }
    }

    /// <summary>Работа копии: дождаться закрытия окна, поставить новую версию и открыть её. При неудаче открывает прежнюю.</summary>
    public static void Install(int window, string setup, string sha256, string previous)
    {
        try
        {
            using var w = Process.GetProcessById(window);
            w.WaitForExit(30_000);
        }
        catch (ArgumentException) { } // уже закрылось

        string? error = null;
        try
        {
            // Файл открыт до конца установки: подменить его после проверки нельзя.
            using var f = new FileStream(setup, FileMode.Open, FileAccess.Read, FileShare.Read);
            Verify(f, sha256);
            using var p = Process.Start(new ProcessStartInfo(setup, "/S") { UseShellExecute = true, Verb = "runas" });
            p.WaitForExit();
            error = p.ExitCode switch
            {
                0 => null,
                // Коды из setup.nsi
                3 => "Программа занята: идёт обновление базы или окно открыто у другого пользователя. Повторите позже.",
                4 => "Не удалось записать файлы программы. Скачайте установщик вручную и запустите его.",
                5 => "Нужна Windows 10 или Windows Server 2016 и новее с .NET Framework 4.6.2.",
                var code => $"Установщик завершился с кодом {code}.",
            };
        }
        catch (Win32Exception e) when (e.NativeErrorCode == 1223) { error = "Установка отменена: Windows не получила разрешение администратора."; }
        catch (Exception e) when (e is Win32Exception or UserError or IOException or UnauthorizedAccessException) { error = e.Message; }

        var next = error == null ? Installed : previous;
        if (error != null) Ui.Error(null, new UserError("Программа не обновлена. " + error));
        using var _ = Process.Start(new ProcessStartInfo(next, V8Tool.Join(new[] { "--cleanup", Path.GetDirectoryName(setup)! })) { UseShellExecute = false });
    }

    /// <summary>Удаляет временный каталог прошлой установки. Чужие каталоги не трогает.</summary>
    public static async Task Cleanup(string dir)
    {
        var temp = Path.GetFullPath(Path.GetTempPath()).TrimEnd('\\');
        if (!string.Equals(Path.GetDirectoryName(dir), temp, StringComparison.OrdinalIgnoreCase) || !Path.GetFileName(dir).StartsWith("v8tool-ui-")) return;
        for (var i = 0; i < 10 && Directory.Exists(dir); i++)
        {
            await Task.Delay(500); // копия программы ещё завершается
            V8Tool.Delete(dir);
        }
    }

    /// <summary>Программа запущена из распакованного архива, а не из каталога установки.</summary>
    public static bool Portable => !string.Equals(typeof(Updater).Assembly.Location, Installed, StringComparison.OrdinalIgnoreCase);

    static string Installed => Path.Combine(
        Environment.GetEnvironmentVariable("ProgramW6432") ?? Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), "v8tool", "v8tool-ui.exe");

    static void Verify(Stream f, string sha256)
    {
        using var sha = SHA256.Create();
        var hash = BitConverter.ToString(sha.ComputeHash(f)).Replace("-", "");
        if (!hash.Equals(sha256, StringComparison.OrdinalIgnoreCase)) throw new UserError("Установщик повреждён: контрольная сумма не совпала. Повторите загрузку.");
    }

    static Task Get(Uri url, Stream to, IProgress<int>? percent, CancellationToken stop)
    {
        if (url.Scheme != "https" && !url.IsLoopback) throw new UserError("GitHub дал незащищённый адрес " + url.Host);
        return Http.Get(url, Api, "GitHub", null, code => code switch
        {
            HttpStatusCode.Forbidden or (HttpStatusCode)429 => "GitHub временно ограничил запросы с этого адреса. Повторите через час.",
            HttpStatusCode.NotFound => "GitHub не нашёл релизов программы",
            _ => null,
        }, to, percent, stop);
    }
}
