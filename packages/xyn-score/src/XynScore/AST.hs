{-# LANGUAGE LambdaCase #-}

module XynScore.AST
  ( SrcLoc (..)
  , NoteName (..)
  , Accidental (..)
  , Pitch (..)
  , RawDur (..)
  , Transform (..)
  , Expr (..)
  , TrackDef (..)
  , Decl (..)
  , Program (..)
  , exprAnn
  , declAnn
  , pitchToMidi
  , midiToPitch
  , transposePitch
  , reservedWords
  ) where

import Data.List.NonEmpty (NonEmpty)
import Data.Text (Text)

-- | Source location attached to AST nodes for semantic error reporting.
data SrcLoc = SrcLoc
  { srcFile :: !FilePath
  , srcLine :: !Int
  , srcCol  :: !Int
  } deriving (Show, Eq, Ord)

-- | Diatonic pitch class letters.
data NoteName = C | D | E | F | G | A | B
  deriving (Show, Eq, Ord, Enum, Bounded)

-- | Chromatic alteration of a pitch.
data Accidental = Natural | Sharp | Flat
  deriving (Show, Eq, Ord, Enum, Bounded)

-- | Scientific pitch notation (e.g. C4 = middle C = MIDI 60).
data Pitch = Pitch
  { pitchName   :: !NoteName
  , pitchAcc    :: !Accidental
  , pitchOctave :: !Int
  } deriving (Show, Eq, Ord)

-- | Unchecked rational duration as written in source (numerator / denominator).
data RawDur = RawDur
  { durNum :: !Integer
  , durDen :: !Integer
  } deriving (Show, Eq, Ord)

-- | First-class transform argument to @every N (...)@.
data Transform
  = TrTranspose !Int
  | TrReverse
  deriving (Show, Eq, Ord)

-- | Pattern expression AST parameterized by annotation type @ann@.
data Expr ann
  = ENote !ann !Pitch !RawDur
  | ERest !ann !RawDur
  | EChord !ann !(NonEmpty Pitch) !RawDur
  | ERef !ann !Text
  | ESeq !ann ![Expr ann]
  | EPar !ann !(NonEmpty [Expr ann])
  | ERepeat !ann !Int !(Expr ann)
  | ETranspose !ann !Int !(Expr ann)
  | EReverse !ann !(Expr ann)
  | EEvery !ann !Int !Transform !(Expr ann)
  | EVelocity !ann !Int !(Expr ann)
  deriving (Show, Eq, Ord, Functor, Foldable, Traversable)

-- | Top-level track definition payload.
data TrackDef ann = TrackDef
  { trackName    :: !Text
  , trackChannel :: !(Maybe Int)
  , trackProgram :: !(Maybe Int)
  , trackBody    :: !(Expr ann)
  } deriving (Show, Eq, Ord, Functor, Foldable, Traversable)

-- | Top-level declarations in a @.xyn@ program.
data Decl ann
  = DTempo !ann !Int
  | DPattern !ann !Text !(Expr ann)
  | DTrack !ann !(TrackDef ann)
  deriving (Show, Eq, Ord, Functor, Foldable, Traversable)

-- | Full @xyn-score@ program.
newtype Program ann = Program
  { progDecls :: [Decl ann]
  } deriving (Show, Eq, Ord, Functor, Foldable, Traversable)

-- | Extract the annotation from the root of an expression.
exprAnn :: Expr ann -> ann
exprAnn = \case
  ENote a _ _      -> a
  ERest a _        -> a
  EChord a _ _     -> a
  ERef a _         -> a
  ESeq a _         -> a
  EPar a _         -> a
  ERepeat a _ _    -> a
  ETranspose a _ _ -> a
  EReverse a _     -> a
  EEvery a _ _ _   -> a
  EVelocity a _ _  -> a

-- | Extract the annotation from a top-level declaration.
declAnn :: Decl ann -> ann
declAnn = \case
  DTempo a _     -> a
  DPattern a _ _ -> a
  DTrack a _     -> a

noteSemitone :: NoteName -> Int
noteSemitone = \case
  C -> 0
  D -> 2
  E -> 4
  F -> 5
  G -> 7
  A -> 9
  B -> 11

accSemitone :: Accidental -> Int
accSemitone = \case
  Natural -> 0
  Sharp   -> 1
  Flat    -> (-1)

-- | Convert scientific pitch to unbounded MIDI note number (C4 = 60).
pitchToMidi :: Pitch -> Int
pitchToMidi (Pitch n a oct) = (oct + 1) * 12 + noteSemitone n + accSemitone a

-- | Convert an integer MIDI note number back to a Pitch (using sharps).
midiToPitch :: Int -> Pitch
midiToPitch m =
  let (octQ, semi) = m `divMod` 12
      (n, a) = case semi of
        0  -> (C, Natural)
        1  -> (C, Sharp)
        2  -> (D, Natural)
        3  -> (D, Sharp)
        4  -> (E, Natural)
        5  -> (F, Natural)
        6  -> (F, Sharp)
        7  -> (G, Natural)
        8  -> (G, Sharp)
        9  -> (A, Natural)
        10 -> (A, Sharp)
        _  -> (B, Natural)
  in Pitch n a (octQ - 1)

-- | Transpose a pitch by @k@ semitones. Preserves spelling when @k == 0@.
transposePitch :: Int -> Pitch -> Pitch
transposePitch 0 p = p
transposePitch k p = midiToPitch (pitchToMidi p + k)

-- | Keywords reserved by the grammar.
reservedWords :: [Text]
reservedWords =
  [ "tempo"
  , "pattern"
  , "track"
  , "channel"
  , "program"
  , "par"
  , "repeat"
  , "transpose"
  , "reverse"
  , "every"
  , "velocity"
  ]
