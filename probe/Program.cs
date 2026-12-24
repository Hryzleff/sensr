using System;
using System.Buffers;
using System.Globalization;
using System.IO;
using System.Runtime.InteropServices;
using System.Security.Principal;
using System.Text;
using System.Text.Json;
using LibreHardwareMonitor.Hardware;
using Microsoft.Win32;

internal static class Program
{
    [DllImport("kernel32.dll")]
    private static extern IntPtr GetCurrentProcess();

    [DllImport("psapi.dll")]
    private static extern bool EmptyWorkingSet(IntPtr hProcess);

    private sealed class UpdateVisitor : IVisitor
    {
        public void VisitComputer(IComputer computer) => computer.Traverse(this);
        public void VisitHardware(IHardware hardware)
        {
            try
            {
                hardware.Update();
                foreach (var sub in hardware.SubHardware)
                    sub.Accept(this);
            }
            catch
            {
                // Keep polling other devices if a single driver hiccups
            }
        }
        public void VisitSensor(ISensor sensor) { }
        public void VisitParameter(IParameter parameter) { }
    }

    private static bool IsElevated()
    {
        try
        {
            using var id = WindowsIdentity.GetCurrent();
            return new WindowsPrincipal(id).IsInRole(WindowsBuiltInRole.Administrator);
        }
        catch
        {
            return false;
        }
    }

    private static bool IsPawnIoInstalled()
    {
        try
        {
            using var key = Registry.LocalMachine.OpenSubKey(@"SYSTEM\CurrentControlSet\Services\PawnIO");
            return key != null;
        }
        catch
        {
            return false;
        }
    }

    private static string FormatRaw(ISensor sensor, float val)
    {
        return sensor.SensorType switch
        {
            SensorType.Throughput => val >= 1048576f
                ? $"{(val / 1048576f).ToString("F1", CultureInfo.InvariantCulture)} MB/s"
                : val >= 1024f
                    ? $"{(val / 1024f).ToString("F1", CultureInfo.InvariantCulture)} KB/s"
                    : $"{val.ToString("F0", CultureInfo.InvariantCulture)} B/s",
            SensorType.Temperature => $"{val.ToString("F1", CultureInfo.InvariantCulture)} °C",
            SensorType.Load => $"{val.ToString("F1", CultureInfo.InvariantCulture)} %",
            SensorType.Power => $"{val.ToString("F1", CultureInfo.InvariantCulture)} W",
            SensorType.Fan => $"{val.ToString("F0", CultureInfo.InvariantCulture)} RPM",
            SensorType.Clock => $"{val.ToString("F0", CultureInfo.InvariantCulture)} MHz",
            SensorType.Data => $"{val.ToString("F1", CultureInfo.InvariantCulture)} GB",
            _ => val.ToString("F1", CultureInfo.InvariantCulture),
        };
    }

    private static bool IsRelevantType(SensorType st) =>
        st is SensorType.Temperature
            or SensorType.Load
            or SensorType.Power
            or SensorType.Fan
            or SensorType.Clock
            or SensorType.Throughput
            or SensorType.Data;

    private static void WriteHardwareSensors(Utf8JsonWriter w, IHardware hw, string parentName, bool elevated)
    {
        var hwName = string.IsNullOrEmpty(hw.Name) ? parentName : hw.Name;
        foreach (var s in hw.Sensors)
        {
            if (!IsRelevantType(s.SensorType)) continue;
            var val = s.Value;
            if (!val.HasValue || float.IsNaN(val.Value) || float.IsInfinity(val.Value)) continue;
            if (s.SensorType == SensorType.Temperature && (val.Value <= 0.0f || val.Value > 150.0f)) continue;
            if (s.SensorType == SensorType.Clock && val.Value <= 0.0f) continue;
            if (!elevated && s.SensorType == SensorType.Power && val.Value <= 0.0f) continue;

            w.WriteStartObject();
            w.WriteString("id", s.Identifier.ToString());
            w.WriteString("name", s.Name ?? "");
            w.WriteString("hw", hwName);
            w.WriteNumber("val", Math.Round(val.Value, 2));
            if (s.Min.HasValue && float.IsFinite(s.Min.Value))
                w.WriteNumber("min", Math.Round(s.Min.Value, 2));
            if (s.Max.HasValue && float.IsFinite(s.Max.Value))
                w.WriteNumber("max", Math.Round(s.Max.Value, 2));
            w.WriteString("raw", FormatRaw(s, val.Value));
            w.WriteEndObject();
        }
        foreach (var sub in hw.SubHardware)
            WriteHardwareSensors(w, sub, hwName, elevated);
    }

    private static void EmitSnapshot(
        Stream stdout,
        ArrayBufferWriter<byte> buf,
        Computer computer,
        bool elevated,
        bool pawnio)
    {
        buf.Clear();
        using (var w = new Utf8JsonWriter(buf))
        {
            w.WriteStartObject();
            w.WriteBoolean("elevated", elevated);
            w.WriteBoolean("pawnio", pawnio);
            w.WriteStartArray("sensors");
            foreach (var hw in computer.Hardware)
                WriteHardwareSensors(w, hw, hw.Name ?? "", elevated);
            w.WriteEndArray();
            w.WriteEndObject();
        }
        stdout.Write(buf.WrittenSpan);
        stdout.WriteByte((byte)'\n');
        stdout.Flush();
    }

    public static int Main(string[] args)
    {
        Console.InputEncoding = Encoding.UTF8;
        Console.OutputEncoding = Encoding.UTF8;

        var once = args.Length > 0 && args[0] == "--once";
        var elevated = IsElevated();
        var pawnio = IsPawnIoInstalled();

        var computer = new Computer
        {
            IsCpuEnabled = true,
            IsGpuEnabled = true,
            IsMemoryEnabled = true,
            IsMotherboardEnabled = true,
            IsControllerEnabled = true,
            IsNetworkEnabled = true,
            IsStorageEnabled = true,
        };

        var visitor = new UpdateVisitor();
        var buf = new ArrayBufferWriter<byte>(32 * 1024);
        var stdout = Console.OpenStandardOutput();

        try
        {
            computer.Open();
            computer.Accept(visitor);

            // Trim cold startup memory right after opening hardware handles
            GC.Collect(2, GCCollectionMode.Aggressive, true, true);
            GC.WaitForPendingFinalizers();
            GC.Collect(2, GCCollectionMode.Aggressive, true, true);
            EmptyWorkingSet(GetCurrentProcess());

            if (once)
            {
                EmitSnapshot(stdout, buf, computer, elevated, pawnio);
                return 0;
            }

            // Signal readiness and serve on-demand polls over stdin/stdout pipe
            int polls = 0;
            string? line;
            while ((line = Console.In.ReadLine()) != null)
            {
                var cmd = line.Trim();
                if (cmd == "quit") break;
                if (cmd == "poll")
                {
                    computer.Accept(visitor);
                    EmitSnapshot(stdout, buf, computer, elevated, pawnio);
                    polls++;
                    if (polls % 60 == 0)
                    {
                        GC.Collect(1, GCCollectionMode.Optimized, false);
                        EmptyWorkingSet(GetCurrentProcess());
                    }
                }
            }
            return 0;
        }
        catch (Exception ex)
        {
            Console.Error.WriteLine(ex.Message);
            return 1;
        }
        finally
        {
            try { computer.Close(); } catch { }
        }
    }
}
