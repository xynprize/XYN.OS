{-# LANGUAGE LambdaCase #-}

module XynScore.Pretty
  ( prettyProgram
  , prettyDecl
  , prettyExpr
  , prettyTransform
  , prettyPitch
  , prettyDur
  , prettyStringLit
  , prettySrcLoc
  ) where

import Data.Char (ord)
import qualified Data.List.NonEmpty as NE
import Data.Text (Text)
import qualified Data.Text as T
import Numeric (showHex)
import XynScore.AST

-- | Pretty-print a full program cleanly for display or round-trip parsing.
prettyProgram :: Program ann -> Text
prettyProgram (Program decls) =
  T.intercalate "\n\n" (map prettyDecl decls) <> if null decls then "" else "\n"

-- | Pretty-print a top-level declaration.
prettyDecl :: Decl ann -> Text
prettyDecl = \case
  DTempo _ bpm ->
    "tempo " <> T.pack (show bpm)
  DPattern _ name body ->
    "pattern " <> name <> " = " <> prettyExpr body
  DTrack _ TrackDef{..} ->
    let chanTxt = maybe "" (\c -> " channel " <> T.pack (show c)) trackChannel
        progTxt = maybe "" (\p -> " program " <> T.pack (show p)) trackProgram
    in "track " <> prettyStringLit trackName <> chanTxt <> progTxt <> " " <> prettyExpr trackBody

-- | Pretty-print a pattern expression.
prettyExpr :: Expr ann -> Text
prettyExpr = \case
  ENote _ p d ->
    prettyPitch p <> ":" <> prettyDur d
  ERest _ d ->
    "~:" <> prettyDur d
  EChord _ ps d ->
    "[" <> T.unwords (map prettyPitch (NE.toList ps)) <> "]:" <> prettyDur d
  ERef _ name ->
    "@" <> name
  ESeq _ [] ->
    "{}"
  ESeq _ xs ->
    "{ " <> T.unwords (map prettyExpr xs) <> " }"
  EPar _ branches ->
    let fmtBranch = T.unwords . map prettyExpr
    in "par { " <> T.intercalate " | " (map fmtBranch (NE.toList branches)) <> " }"
  ERepeat _ n body ->
    "repeat " <> T.pack (show n) <> " " <> prettyExpr body
  ETranspose _ k body ->
    "transpose " <> T.pack (show k) <> " " <> prettyExpr body
  EReverse _ body ->
    "reverse " <> prettyExpr body
  EEvery _ n tr body ->
    "every " <> T.pack (show n) <> " (" <> prettyTransform tr <> ") " <> prettyExpr body
  EVelocity _ v body ->
    "velocity " <> T.pack (show v) <> " " <> prettyExpr body

-- | Pretty-print a transform inside @every@.
prettyTransform :: Transform -> Text
prettyTransform = \case
  TrTranspose k -> "transpose " <> T.pack (show k)
  TrReverse     -> "reverse"

-- | Pretty-print a pitch in scientific pitch notation.
prettyPitch :: Pitch -> Text
prettyPitch (Pitch n a oct) =
  prettyNoteName n <> prettyAcc a <> T.pack (show oct)

prettyNoteName :: NoteName -> Text
prettyNoteName = \case
  C -> "C"
  D -> "D"
  E -> "E"
  F -> "F"
  G -> "G"
  A -> "A"
  B -> "B"

prettyAcc :: Accidental -> Text
prettyAcc = \case
  Natural -> ""
  Sharp   -> "#"
  Flat    -> "b"

-- | Pretty-print a raw rational duration.
prettyDur :: RawDur -> Text
prettyDur (RawDur n d) = T.pack (show n) <> "/" <> T.pack (show d)

-- | Pretty-print a string literal with deterministic escapes.
prettyStringLit :: Text -> Text
prettyStringLit t = "\"" <> T.concatMap escapeChar t <> "\""
  where
    escapeChar = \case
      '"'  -> "\\\""
      '\\' -> "\\\\"
      '\n' -> "\\n"
      '\r' -> "\\r"
      '\t' -> "\\t"
      c
        | c < ' ' || c == '\DEL' ->
            "\\u{" <> T.pack (showHex (ord c) "") <> "}"
        | otherwise ->
            T.singleton c

-- | Format a source location as @file:line:col@.
prettySrcLoc :: SrcLoc -> Text
prettySrcLoc (SrcLoc f l c) =
  T.pack f <> ":" <> T.pack (show l) <> ":" <> T.pack (show c)
