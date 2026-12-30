import { fireEvent, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, expect, it, vi } from "vitest";
import { AppSidebar } from "./app-sidebar";

vi.mock("@/context/auth-context", () => ({
  useAuth: () => ({ logout: vi.fn(), requiresAuth: false }),
}));
vi.mock("@/features/profiles/profile-menu", () => ({ ProfileMenu: () => null }));
vi.mock("./connect-nav-item", () => ({ ConnectNavItem: () => null }));

const renderSidebar = () =>
  render(
    <MemoryRouter>
      <AppSidebar navigation={{ primary: [] }} />
    </MemoryRouter>,
  );

beforeEach(() => localStorage.clear());

it("remembers that the sidebar was expanded", () => {
  const { unmount } = renderSidebar();
  fireEvent.click(screen.getByRole("button", { name: "Expand Sidebar" }));
  unmount();

  renderSidebar();

  expect(screen.getByRole("button", { name: "Collapse Sidebar" })).toBeInTheDocument();
});
