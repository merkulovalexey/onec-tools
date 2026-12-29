using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using System.Web.Script.Serialization;

namespace V8ToolUi;

/// <summary>Проверка от имени раннера: всё, что понадобится заданию CI, кроме самого обновления.</summary>
/// <remarks>Копия программы работает под учётной записью службы с её собственным окружением. Пароли она получает через
/// стандартный ввод: командную строку видят другие процессы.</remarks>
static class Probe
{
    /// <summary>Последняя строка удачной проверки. Без неё проверка не пройдена, даже если копия завершилась с кодом 0.</summary>
    const string Passed = "v8tool: проверка пройдена";

    public sealed class Request
    {
        public string Target = "", Allowed = "", State = "", Password = "", PasswordVariable = "", ClusterPassword = "";
        /// <summary>null — копию делает своя команда, её проверить нельзя.</summary>
        public string? Copies;
        public List<string> Files = new();
    }

    /// <summary>true — раннер сможет обновлять базу. Ход проверки приходит в line.</summary>
    public static async Task<bool> Start(string account, string password, Request r, Action<string> line, CancellationToken stop)
    {
        // Файлы релиза лежат во временном каталоге пользователя, раннеру он недоступен.
        var dir = Directory.CreateDirectory(Path.Combine(Runner.Home, "check-" + Guid.NewGuid().ToString("N"))).FullName;
        try
        {
            var from = r.Files;
            r.Files = await Task.Run(() => from.Select((f, i) =>
            {
                var to = Path.Combine(dir, i + Path.GetExtension(f));
                File.Copy(f, to);
                return to;
            }).ToList(), stop);
            var name = account.Trim().Split(new[] { '\\' }, 2);
            using var secret = new System.Security.SecureString();
            foreach (var c in password) secret.AppendChar(c);
            var info = new ProcessStartInfo(typeof(Probe).Assembly.Location, "--probe")
            {
                UseShellExecute = false, CreateNoWindow = true, WorkingDirectory = dir,
#if !TEST_LOGON // Wine не умеет запускать программы от имени другого пользователя
                Domain = name.Length == 2 ? name[0] : name[0].Contains("@") ? null : ".", UserName = name.Last(), Password = secret, LoadUserProfile = true,
#endif
                RedirectStandardInput = true, RedirectStandardOutput = true, StandardOutputEncoding = Encoding.UTF8,
            };
            using var p = Begin(info, account);
            using var _ = stop.Register(() => V8Tool.KillTree(p));
            var input = Encoding.UTF8.GetBytes(new JavaScriptSerializer().Serialize(r));
            using (var to = p.StandardInput.BaseStream) await to.WriteAsync(input, 0, input.Length);
            var passed = false;
            while (await p.StandardOutput.ReadLineAsync() is { } s)
            {
                passed = s == Passed;
                if (!passed) line(s);
            }
            await Task.Run(() => p.WaitForExit());
            stop.ThrowIfCancellationRequested();
            return passed && p.ExitCode == 0;
        }
        finally { V8Tool.Delete(dir); }
    }

    static Process Begin(ProcessStartInfo info, string account)
    {
        try { return Process.Start(info); }
        catch (Win32Exception e)
        {
            throw new UserError(e.NativeErrorCode switch
            {
                1326 => $"Неверный пароль Windows для {account}.",
                1327 or 1331 or 1330 or 1907 => $"Windows не пускает {account}: {e.Message}",
                1385 => $"Учётной записи {account} запрещён локальный вход, поэтому проверить её отсюда нельзя. Службе это не мешает: проверьте раннер заданием в GitLab.",
                _ => $"Не удалось запустить проверку от имени {account}: {e.Message}",
            });
        }
    }

    /// <summary>Работа копии под учётной записью раннера. Возвращает код выхода.</summary>
    public static int Run()
    {
        using var output = new StreamWriter(Console.OpenStandardOutput(), new UTF8Encoding(false)) { AutoFlush = true };
        var good = true;
        void Step(string what, Func<string> work)
        {
            output.WriteLine(what + "…");
            try { output.WriteLine("    " + work()); }
            catch (Exception e)
            {
                good = false;
                output.WriteLine("    ОШИБКА: " + (e is UserError or UnauthorizedAccessException or IOException ? e.Message : e.ToString()).Replace("\n", "\n    "));
            }
        }
        Request r;
        using (var input = new StreamReader(Console.OpenStandardInput(), Encoding.UTF8))
            r = new JavaScriptSerializer { MaxJsonLength = int.MaxValue }.Deserialize<Request>(input.ReadToEnd());
        Environment.SetEnvironmentVariable("V8TOOL_STATE", r.State);
        Environment.SetEnvironmentVariable("V8TOOL_CLUSTER_PASSWORD", r.ClusterPassword == "" ? null : r.ClusterPassword);
        if (r.PasswordVariable != "") Environment.SetEnvironmentVariable(r.PasswordVariable, r.Password);

        output.WriteLine($"Вход в Windows: {Environment.UserDomainName}\\{Environment.UserName}");
        Step("Список разрешённых баз", () => Allowed.Contains(r.Allowed) ? "база в списке" : throw new UserError($"Базы {r.Allowed} в списке нет"));
        if (r.Copies != null) Step("Запись в папку копий", () =>
        {
            using (File.Create(Path.Combine(r.Copies, "v8tool-" + Guid.NewGuid().ToString("N") + ".tmp"), 1, FileOptions.DeleteOnClose)) { }
            return "получилась";
        });
        Step("Сравнение релиза с базой, может занять несколько минут", () =>
        {
            var plan = V8Tool.PlanBy(Runner.Config, r.Target, r.Files, r.Password).GetAwaiter().GetResult();
            return plan.code switch
            {
                0 => "база уже совпадает с релизом",
                3 => "есть отличия, структура базы не меняется: раннер обновит базу сам",
                _ => "может измениться структура базы: раннер будет ждать согласия",
            };
        });
        if (good) output.WriteLine(Passed);
        return good ? 0 : 1;
    }
}
