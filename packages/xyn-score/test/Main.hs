{-# LANGUAGE LambdaCase #-}

module Main (main) where

import Control.Monad (void)
import qualified Data.ByteString.Lazy as BSL
import Data.List.NonEmpty (NonEmpty (..))
import qualified Data.Map.Strict as Map
import Data.Text (Text)
import qualified Data.Text as T
import qualified Data.Text.Encoding as TE
import qualified Data.Text.IO as TIO
import System.IO (hClose)
import System.IO.Temp (withSystemTempFile)
import Test.QuickCheck
import Test.Tasty
import Test.Tasty.Golden (goldenVsString)
import Test.Tasty.HUnit
import Test.Tasty.QuickCheck (testProperty)
import XynScore.AST
import XynScore.Checker
import XynScore.Eval
import XynScore.Midi
import XynScore.Parser
import XynScore.Pretty
import ZMidi.Core
  ( MidiEvent (..)
  , MidiFile (..)
  , MidiFormat (..)
  , MidiHeader (..)
  , MidiMetaEvent (..)
  , MidiTimeDivision (..)
  , MidiTrack (..)
  , MidiVoiceEvent (..)
  , readMidi
  , writeMidi
  )

main :: IO ()
main = defaultMain tests

tests :: TestTree
tests = testGroup "xyn-score"
  [ parserRoundTripTests
  , transformLawTests
  , parserErrorTests
  , checkerTests
  , midiTests
  , goldenTests
  ]

--------------------------------------------------------------------------------
-- QuickCheck Generators
--------------------------------------------------------------------------------

genNoteName :: Gen NoteName
genNoteName = arbitraryBoundedEnum

genAccidental :: Gen Accidental
genAccidental = arbitraryBoundedEnum

genPitch :: Gen Pitch
genPitch = Pitch <$> genNoteName <*> genAccidental <*> chooseInt (-2, 10)

genValidPitch :: Gen Pitch
genValidPitch = Pitch <$> genNoteName <*> genAccidental <*> chooseInt (1, 7)

genRawDur :: Gen RawDur
genRawDur = RawDur <$> arbitrary <*> arbitrary

genValidDur :: Gen RawDur
genValidDur = RawDur <$> chooseInteger (1, 8) <*> elements [1, 2, 3, 4, 6, 8, 12, 16]

genIdent :: Gen Text
genIdent = do
  firstChar <- elements (['a' .. 'z'] ++ ['A' .. 'Z'] ++ ['_'])
  restChars <- listOf $ elements (['a' .. 'z'] ++ ['A' .. 'Z'] ++ ['0' .. '9'] ++ ['_'])
  let ident = T.pack (firstChar : take 10 restChars)
  if ident `elem` reservedWords
    then pure ("pat_" <> ident)
    else pure ident

genTrackName :: Gen Text
genTrackName = T.pack <$> listOf (elements (['a' .. 'z'] ++ ['A' .. 'Z'] ++ ['0' .. '9'] ++ [' ', '-', '_', '"', '\\', '\n', '\t', '\x07', '♪']))

genTransform :: Gen Transform
genTransform = oneof
  [ TrTranspose <$> chooseInt (-24, 24)
  , pure TrReverse
  ]

genNonEmpty :: Gen a -> Gen (NonEmpty a)
genNonEmpty g = (:|) <$> g <*> scale (`div` 2) (listOf g)

-- | Arbitrary syntactic expression (includes negative/zero values for round-trip stress).
genExpr :: Gen (Expr ())
genExpr = sized go
  where
    go n
      | n <= 0 = oneof
          [ ENote () <$> genPitch <*> genRawDur
          , ERest () <$> genRawDur
          , EChord () <$> genNonEmpty genPitch <*> genRawDur
          , ERef () <$> genIdent
          ]
      | otherwise =
          let sub = go (n `div` 3)
          in oneof
               [ ENote () <$> genPitch <*> genRawDur
               , ERest () <$> genRawDur
               , EChord () <$> genNonEmpty genPitch <*> genRawDur
               , ERef () <$> genIdent
               , ESeq () <$> resize 4 (listOf sub)
               , EPar () <$> resize 3 (genNonEmpty (resize 3 (listOf sub)))
               , ERepeat () <$> arbitrary <*> sub
               , ETranspose () <$> arbitrary <*> sub
               , EReverse () <$> sub
               , EEvery () <$> arbitrary <*> genTransform <*> sub
               , EVelocity () <$> arbitrary <*> sub
               ]

genDecl :: Gen (Decl ())
genDecl = oneof
  [ DTempo () <$> arbitrary
  , DPattern () <$> genIdent <*> resize 6 genExpr
  , DTrack () <$> (TrackDef <$> genTrackName <*> arbitrary <*> arbitrary <*> resize 6 genExpr)
  ]

genProgram :: Gen (Program ())
genProgram = Program <$> resize 6 (listOf genDecl)

-- | Valid acyclic expression & pattern environment for semantic evaluation laws.
genValidEnvAndExpr :: Gen (EvalEnv, Expr ())
genValidEnvAndExpr = do
  p1 <- genValidExpr []
  p2 <- genValidExpr ["p1"]
  let pats = Map.fromList [("p1", p1), ("p2", p2)]
  expr <- genValidExpr ["p1", "p2"]
  iter <- chooseInt (1, 16)
  pure ((defaultEvalEnv pats) { envIter = iter }, expr)

genValidExpr :: [Text] -> Gen (Expr ())
genValidExpr refs = sized go
  where
    refGen
      | null refs = []
      | otherwise = [ERef () <$> elements refs]
    go n
      | n <= 0 = oneof $
          [ ENote () <$> genValidPitch <*> genValidDur
          , ERest () <$> genValidDur
          , EChord () <$> resize 3 (genNonEmpty genValidPitch) <*> genValidDur
          ] ++ refGen
      | otherwise =
          let sub = go (n `div` 3)
          in oneof $
               [ ENote () <$> genValidPitch <*> genValidDur
               , ERest () <$> genValidDur
               , EChord () <$> resize 3 (genNonEmpty genValidPitch) <*> genValidDur
               , ESeq () <$> resize 4 (listOf sub)
               , EPar () <$> resize 3 (genNonEmpty (resize 3 (listOf sub)))
               , ERepeat () <$> chooseInt (1, 4) <*> sub
               , ETranspose () <$> chooseInt (-12, 12) <*> sub
               , EReverse () <$> sub
               , EEvery () <$> chooseInt (1, 4) <*> genTransform <*> sub
               , EVelocity () <$> chooseInt (1, 127) <*> sub
               ] ++ refGen

--------------------------------------------------------------------------------
-- 1. Parser Round-Trip Properties
--------------------------------------------------------------------------------

parserRoundTripTests :: TestTree
parserRoundTripTests = testGroup "Parser Round-Trip Properties"
  [ testProperty "parseExpr (prettyExpr e) == Right e" $
      forAll genExpr $ \e ->
        let txt = prettyExpr e
            res = fmap void (parseExprText "<qc-expr>" txt)
        in counterexample ("Printed:\n" <> T.unpack txt) (res === Right e)
  , testProperty "parseProgram (prettyProgram p) == Right p" $
      forAll genProgram $ \p ->
        let txt = prettyProgram p
            res = fmap void (parseProgram "<qc-prog>" txt)
        in counterexample ("Printed:\n" <> T.unpack txt) (res === Right p)
  ]

--------------------------------------------------------------------------------
-- 2. Transform Laws (AST + Evaluator)
--------------------------------------------------------------------------------

transformLawTests :: TestTree
transformLawTests = testGroup "Transform Laws"
  [ testProperty "AST: transposeExpr 0 == id" $
      forAll genExpr $ \e ->
        transposeExpr 0 e === e
  , testProperty "AST: reverseExpr . reverseExpr == id" $
      forAll genExpr $ \e ->
        reverseExpr (reverseExpr e) === e
  , testProperty "AST: exprDuration preserved by transposeExpr k" $
      forAll genValidEnvAndExpr $ \(env, e) ->
        forAll (chooseInt (-24, 24)) $ \k ->
          exprDuration (envPatterns env) (transposeExpr k e)
            === exprDuration (envPatterns env) e
  , testProperty "Eval: transpose 0 == id" $
      forAll genValidEnvAndExpr $ \(env, e) ->
        evalExpr env (ETranspose () 0 e) === evalExpr env e
  , testProperty "Eval: reverse . reverse == id" $
      forAll genValidEnvAndExpr $ \(env, e) ->
        evalExpr env (EReverse () (EReverse () e)) === evalExpr env e
  , testProperty "Eval: total duration preserved by transpose k" $
      forAll genValidEnvAndExpr $ \(env, e) ->
        forAll (chooseInt (-36, 36)) $ \k ->
          tlDuration (evalExpr env (ETranspose () k e))
            === tlDuration (evalExpr env e)
  , testProperty "Eval: transpose commutes with reverse" $
      forAll genValidEnvAndExpr $ \(env, e) ->
        forAll (chooseInt (-12, 12)) $ \k ->
          evalExpr env (ETranspose () k (EReverse () e))
            === evalExpr env (EReverse () (ETranspose () k e))
  , testProperty "Eval: par layering is commutative" $
      forAll genValidEnvAndExpr $ \(env, a) ->
        forAll (genValidExpr (Map.keys (envPatterns env))) $ \b ->
          evalExpr env (EPar () ([a] :| [[b]]))
            === evalExpr env (EPar () ([b] :| [[a]]))
  ]

--------------------------------------------------------------------------------
-- 3. Parser Error Reporting Tests (Line / Column)
--------------------------------------------------------------------------------

parserErrorTests :: TestTree
parserErrorTests = testGroup "Parser Error Reporting"
  [ testCase "reports line and column when note duration colon is missing" $ do
      let src = "tempo 120\ntrack \"t\" {\n  C4 1/4\n}\n"
      case parseProgram "bad.xyn" src of
        Right _  -> assertFailure "expected parse error"
        Left msg -> do
          assertBool ("expected file:line:col in:\n" <> T.unpack msg) ("bad.xyn:3:6" `T.isInfixOf` msg)
  , testCase "rejects reserved keyword used as pattern name" $ do
      let src = "pattern reverse = { C4:1/4 }\ntrack \"t\" { @reverse }\n"
      case parseProgram "kw.xyn" src of
        Right _  -> assertFailure "expected parse error"
        Left msg -> do
          assertBool ("expected reserved keyword message in:\n" <> T.unpack msg) ("reserved keyword" `T.isInfixOf` msg)
          assertBool ("expected line 1 in:\n" <> T.unpack msg) ("kw.xyn:1:" `T.isInfixOf` msg)
  , testCase "rejects empty chord with line and column" $ do
      let src = "track \"t\" {\n  []:1/4\n}\n"
      case parseProgram "chord.xyn" src of
        Right _  -> assertFailure "expected parse error"
        Left msg ->
          assertBool ("expected line 2 col 4 in:\n" <> T.unpack msg) ("chord.xyn:2:4" `T.isInfixOf` msg)
  ]

--------------------------------------------------------------------------------
-- 4. Semantic Checker Tests
--------------------------------------------------------------------------------

expectCheckErr :: Text -> Text -> Assertion
expectCheckErr expectedSubstr src = do
  ast <- case parseProgram "check.xyn" src of
    Left err -> assertFailure ("unexpected parse error: " <> T.unpack err)
    Right p  -> pure p
  case checkProgram ast of
    Right _ -> assertFailure ("expected check error containing " <> show expectedSubstr)
    Left errs ->
      let rendered = formatCheckErrors errs
      in assertBool
           ("expected " <> show expectedSubstr <> " in:\n" <> T.unpack rendered)
           (expectedSubstr `T.isInfixOf` rendered)

checkerTests :: TestTree
checkerTests = testGroup "Semantic Checker"
  [ testCase "undefined pattern reference includes line/col" $
      expectCheckErr "check.xyn:2:13: error: undefined pattern reference: @ghost"
        "tempo 120\ntrack \"t\" { @ghost }\n"
  , testCase "detects direct pattern self-cycle" $
      expectCheckErr "cyclic pattern reference: @a -> @a"
        "pattern a = { @a }\ntrack \"t\" { @a }\n"
  , testCase "detects mutual pattern cycle" $
      expectCheckErr "cyclic pattern reference: @a -> @b -> @a"
        "pattern a = { @b }\npattern b = { @a }\ntrack \"t\" { @a }\n"
  , testCase "rejects zero duration numerator" $
      expectCheckErr "duration numerator must be > 0"
        "track \"t\" { C4:0/4 }\n"
  , testCase "rejects zero duration denominator" $
      expectCheckErr "duration denominator must be > 0"
        "track \"t\" { C4:1/0 }\n"
  , testCase "rejects negative duration" $
      expectCheckErr "duration numerator must be > 0"
        "track \"t\" { ~:-1/4 }\n"
  , testCase "rejects duplicate pattern names" $
      expectCheckErr "duplicate pattern definition: @riff"
        "pattern riff = { C4:1/4 }\npattern riff = { D4:1/4 }\ntrack \"t\" { @riff }\n"
  , testCase "rejects non-positive tempo and duplicate tempo" $ do
      expectCheckErr "tempo must be > 0" "tempo 0\ntrack \"t\" { C4:1/4 }\n"
      expectCheckErr "duplicate tempo declaration" "tempo 120\ntempo 140\ntrack \"t\" { C4:1/4 }\n"
  , testCase "requires at least one track" $
      expectCheckErr "must contain at least one track"
        "tempo 120\npattern p = { C4:1/4 }\n"
  , testCase "rejects invalid repeat, every, velocity, channel, program, and pitch" $ do
      expectCheckErr "repeat count must be >= 1" "track \"t\" { repeat 0 { C4:1/4 } }\n"
      expectCheckErr "every period must be >= 1" "track \"t\" { every 0 (reverse) { C4:1/4 } }\n"
      expectCheckErr "velocity must be between 0 and 127" "track \"t\" { velocity 128 { C4:1/4 } }\n"
      expectCheckErr "MIDI channel must be between 1 and 16" "track \"t\" channel 17 { C4:1/4 }\n"
      expectCheckErr "MIDI program must be between 0 and 127" "track \"t\" program 128 { C4:1/4 }\n"
      expectCheckErr "outside valid MIDI range 0..127" "track \"t\" { C10:1/4 }\n"
      expectCheckErr "outside valid MIDI range 0..127" "track \"t\" { C-2:1/4 }\n"
  ]

--------------------------------------------------------------------------------
-- 5. Standard MIDI File Tests
--------------------------------------------------------------------------------

compilePath :: FilePath -> IO ScoreEvents
compilePath path = do
  src <- TIO.readFile path
  ast <- either (assertFailure . T.unpack) pure (parseProgram path src)
  chk <- either (assertFailure . T.unpack . formatCheckErrors) pure (checkProgram ast)
  pure (evalProgram chk)

countNoteEvents :: MidiTrack -> (Int, Int)
countNoteEvents (MidiTrack msgs) = foldr step (0, 0) msgs
  where
    step (_, VoiceEvent _ (NoteOn _ _ _)) (ons, offs)  = (ons + 1, offs)
    step (_, VoiceEvent _ (NoteOff _ _ _)) (ons, offs) = (ons, offs + 1)
    step _ acc                                         = acc

midiTests :: TestTree
midiTests = testGroup "MIDI Serialization & Round-Trip"
  [ testCase "example 1 produces valid Type-1 MIDI with balanced NoteOn/NoteOff" $
      verifyExampleMidi "examples/01-arpeggio.xyn" 500000
  , testCase "example 2 produces valid Type-1 MIDI with balanced NoteOn/NoteOff" $
      verifyExampleMidi "examples/02-chords-and-layers.xyn" 625000
  , testCase "example 3 produces valid Type-1 MIDI with balanced NoteOn/NoteOff" $
      verifyExampleMidi "examples/03-polyrhythm.xyn" 454545
  , testCase "rejects evaluated pitches outside 0..127 when building MIDI" $ do
      let src = "track \"t\" { transpose +100 { C4:1/4 } }\n"
      ast <- either (assertFailure . T.unpack) pure (parseProgram "hi.xyn" src)
      chk <- either (assertFailure . T.unpack . formatCheckErrors) pure (checkProgram ast)
      let score = evalProgram chk
      case scoreToMidiFile score of
        Left (MidiOutOfRangePitch "t" 160) -> pure ()
        other -> assertFailure ("expected MidiOutOfRangePitch, got: " <> show other)
  ]
  where
    verifyExampleMidi path expectedTempoUs = do
      score <- compilePath path
      mf <- either (assertFailure . T.unpack . formatMidiError) pure (scoreToMidiFile score)
      withSystemTempFile "xyn-test.mid" $ \tmpPath h -> do
        hClose h
        writeMidi tmpPath mf
        parsed <- readMidi tmpPath
        case parsed of
          Left err -> assertFailure ("ZMidi.Core.readMidi failed: " <> show err)
          Right (MidiFile hdr trks) -> do
            hdr_format hdr @?= MF1
            time_division hdr @?= TPB midiPpqn
            fromIntegral (num_tracks hdr) @?= 1 + length (seTracks score)
            length trks @?= 1 + length (seTracks score)
            case trks of
              (MidiTrack tempoMsgs : musTracks) -> do
                let hasTempo = any (\(_, ev) -> ev == MetaEvent (SetTempo expectedTempoUs)) tempoMsgs
                assertBool ("expected SetTempo " <> show expectedTempoUs) hasTempo
                mapM_
                  (\(te, mt) -> countNoteEvents mt @?= (length (teEvents te), length (teEvents te)))
                  (zip (seTracks score) musTracks)
              [] -> assertFailure "missing tempo track"

--------------------------------------------------------------------------------
-- 6. Golden Tests for the 3 Example Programs
--------------------------------------------------------------------------------

goldenTests :: TestTree
goldenTests = testGroup "Golden Tests (3 Examples)"
  [ mkGolden "01-arpeggio" "examples/01-arpeggio.xyn" "test/golden/01-arpeggio.events.golden"
  , mkGolden "02-chords-and-layers" "examples/02-chords-and-layers.xyn" "test/golden/02-chords-and-layers.events.golden"
  , mkGolden "03-polyrhythm" "examples/03-polyrhythm.xyn" "test/golden/03-polyrhythm.events.golden"
  ]
  where
    mkGolden name srcPath goldenPath =
      goldenVsString name goldenPath $ do
        score <- compilePath srcPath
        pure (BSL.fromStrict (TE.encodeUtf8 (formatEventsText score)))
