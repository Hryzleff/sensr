using System;
using System.Buffers;
using System.IO;
using System.Text;
using System.Text.Json;
using LibreHardwareMonitor.Hardware;

internal static class Program
{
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

    private static bool IsRelevantType(SensorType st) =>
        st is SensorType.Temperature
            or SensorType.Load
            or SensorType.Power
            or SensorType.Fan
            or SensorType.Clock
            or SensorType.Throughput
            or SensorType.Data;

    private static void WriteHardwareSensors(Utf8JsonWriter w, IHardware hw, string parentName)
    {
        var hwName = string.IsNullOrEmpty(hw.Name) ? parentName : hw.Name;
        foreach (var s in hw.Sensors)
        {
            if (!IsRelevantType(s.SensorType)) continue;
            var val = s.Value;
            if (!val.HasValue || float.IsNaN(val.Value) || float.IsInfinity(val.Value)) continue;
            if (s.SensorType == SensorType.Temperature && (val.Value <= 0.0f || val.Value > 150.0f)) continue;
            if (s.SensorType == SensorType.Clock && val.Value <= 0.0f) continue;

            w.WriteStartObject();
            w.WriteString("id", s.Identifier.ToString());
            w.WriteString("name", s.Name ?? "");
            w.WriteString("hw", hwName);
            w.WriteNumber("val", Math.Round(val.Value, 2));
            if (s.Min.HasValue && float.IsFinite(s.Min.Value))
                w.WriteNumber("min", Math.Round(s.Min.Value, 2));
            if (s.Max.HasValue && float.IsFinite(s.Max.Value))
                w.WriteNumber("max", Math.Round(s.Max.Value, 2));
            w.WriteEndObject();
        }
        foreach (var sub in hw.SubHardware)
            WriteHardwareSensors(w, sub, hwName);
    }

    private static void EmitSnapshot(
        Stream stdout,
        ArrayBufferWriter<byte> buf,
        Computer computer)
    {
        buf.Clear();
        using (var w = new Utf8JsonWriter(buf))
        {
            w.WriteStartObject();
            w.WriteStartArray("sensors");
            foreach (var hw in computer.Hardware)
                WriteHardwareSensors(w, hw, hw.Name ?? "");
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

            if (once)
            {
                EmitSnapshot(stdout, buf, computer);
                return 0;
            }

            string? line;
            while ((line = Console.In.ReadLine()) != null)
            {
                var cmd = line.Trim();
                if (cmd == "quit") break;
                if (cmd == "poll")
                {
                    computer.Accept(visitor);
                    EmitSnapshot(stdout, buf, computer);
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
