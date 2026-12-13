export function Badge({ variant = "default", children }: { variant?: "default" | "dot"; children: React.ReactNode }) {
  return <span data-variant={variant} className="inline-flex items-center gap-1 rounded-md text-xs">{children}</span>;
}
