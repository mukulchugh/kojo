import { Badge } from "../../packages/ui/badge";

export function JobsTable({ jobs }: { jobs: { id: string; name: string }[] }) {
  return (
    <table className="w-full text-sm">
      <thead><tr><th className="text-[11px] uppercase text-muted-foreground">Name</th></tr></thead>
      <tbody>{jobs.map((j) => <tr key={j.id}><td>{j.name}</td></tr>)}</tbody>
    </table>
  );
}
