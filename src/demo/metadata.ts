export type DemoFileMetadata = {
  path: string;
  tags: string[];
  notes: string | null;
  rating: number | null;
  sourceUrl: string | null;
  binding: string;
  candidates: Array<{ id: number }>;
};

export const DEMO_METADATA: DemoFileMetadata[] = [
  {
    path: "/Demo/square.png",
    tags: ["サンプル", "旅行"],
    notes: "デモ用のメモです。",
    rating: 4,
    sourceUrl: "https://example.com/square",
    binding: "bound",
    candidates: [],
  },
  {
    path: "/Demo/portrait.jpg",
    tags: ["旅行"],
    notes: null,
    rating: 3,
    sourceUrl: null,
    binding: "bound",
    candidates: [],
  },
  {
    path: "/Demo/landscape.jpg",
    tags: ["旅行", "海"],
    notes: null,
    rating: null,
    sourceUrl: null,
    binding: "bound",
    candidates: [],
  },
  {
    path: "/Demo/notes.txt",
    tags: ["仕事"],
    notes: "仕事のメモ",
    rating: null,
    sourceUrl: null,
    binding: "bound",
    candidates: [],
  },
  {
    path: "/Demo/scroll-01.jpg",
    tags: ["サンプル"],
    notes: null,
    rating: null,
    sourceUrl: null,
    binding: "bound",
    candidates: [],
  },
  {
    path: "/Demo/scroll-02.jpg",
    tags: ["サンプル", "仕事"],
    notes: null,
    rating: null,
    sourceUrl: null,
    binding: "bound",
    candidates: [],
  },
];
